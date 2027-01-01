//! Fixed-step simulation: a world, a schedule, a seeded RNG and a tick counter.
//!
//! Each [`Sim::step`] runs every system once with a fixed `dt`; nothing reads the wall
//! clock. Systems run on one thread in a fixed order of [`Stage`]s.

use crate::builtin::{SimClock, add_builtin_systems};
use crate::error::{Errors, Result};
use crate::module::{
    EventLog, Modules, SCENE_FOLDER, SceneChange, SceneDir, SimSnapshot, Stage, registry_with,
};
use crate::profile::{ProfileMarks, ProfileSettings, Profiler};
use crate::registry::Registry;
use crate::rng::SimRng;
use crate::scene::{self, Scene};
use bevy_ecs::prelude::*;
use bevy_ecs::schedule::{ConditionWithAccess, SingleThreadedExecutor, SystemKey};
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// A copy of a simulation's whole state taken by [`Sim::capture_state`]. `Send`: turn it
/// into a [`SimSnapshot`] on any thread.
pub struct StateCapture {
    /// The entities, components and resources.
    pub capture: scene::Capture,
    /// The tick the copy was taken at.
    pub tick: u64,
    /// The random generator's state.
    pub rng: u64,
    /// Each module's own saved state, by module name.
    pub modules: std::collections::BTreeMap<&'static str, SavedState>,
}

/// One module's saved state ([`crate::Module::save_later`], decision 1006).
pub enum SavedState {
    /// The bytes, already made.
    Bytes(Vec<u8>),
    /// Makes the bytes, on whichever thread builds the save; `None` leaves the module out, as
    /// [`crate::Module::save`]'s does. In C terms a function pointer with the context it owns.
    Later(Box<dyn FnOnce() -> Option<Vec<u8>> + Send>),
}

/// Makes every module's bytes. Before the scene text: it lets go of state the game still
/// uses, which a tick would otherwise have to copy before changing it.
pub fn module_bytes(
    modules: std::collections::BTreeMap<&'static str, SavedState>,
) -> std::collections::BTreeMap<&'static str, Vec<u8>> {
    modules
        .into_iter()
        .filter_map(|(name, state)| {
            let bytes = match state {
                SavedState::Bytes(b) => Some(b),
                SavedState::Later(make) => make(),
            };
            bytes.map(|b| (name, b))
        })
        .collect()
}

impl StateCapture {
    /// The same snapshot [`Sim::save_state`] would have given at capture time.
    pub fn into_snapshot(self, registry: &Registry) -> SimSnapshot {
        let modules = module_bytes(self.modules);
        SimSnapshot {
            scene: self.capture.into_scene(registry).to_text(),
            tick: self.tick,
            rng: self.rng,
            modules,
        }
    }
}

/// A rollback checkpoint taken by [`Sim::checkpoint`] (decision 0567): copies of every
/// component and resource, the tick, the RNG state and each module's
/// [`crate::Module::checkpoint`] bytes. Restored with [`Sim::rewind`], as often as needed,
/// into the same run only.
pub struct Checkpoint {
    capture: scene::Capture,
    tick: u64,
    rng: u64,
    modules: std::collections::BTreeMap<&'static str, Vec<u8>>,
    /// The scene folder it was taken in (decision 0888); the same run only, so as it is.
    scene_dir: PathBuf,
}

impl Checkpoint {
    /// The tick the checkpoint was taken at (the state before running it).
    /// Ticks run so far.
    pub fn tick(&self) -> u64 {
        self.tick
    }

    /// Entities in the checkpoint.
    pub fn entity_count(&self) -> usize {
        self.capture.entity_count()
    }

    /// The [`Sim::state_hash`] the simulation had at the checkpoint. Builds the scene text, so
    /// it costs what a state hash costs.
    pub fn state_hash(&self, registry: &Registry) -> String {
        let text = self.capture.to_scene(registry).to_text();
        hash_state_text(&text, Some(self.tick), self.rng)
    }
}

/// A running simulation: the ECS world, the systems of every module and the tick loop.
/// Load one with `Engine::load_file` or `Engine::load_text` (`engine-sdk`), then call
/// [`Sim::step`] or [`Sim::run`]. Same scene, seed and input give the same
/// [`Sim::state_hash`] on every machine.
pub struct Sim {
    /// The ECS world. Read it with queries; change it from systems, not from outside a tick.
    pub world: World,
    schedule: Schedule,
    /// Shared with a world build on another thread (decision 0909); never changed once built.
    pub(crate) registry: Arc<Registry>,
    pub(crate) modules: Modules,
    scene_dir: PathBuf,
    /// The folder the first scene was loaded from: snapshots name their scene folder relative
    /// to it (decision 0888).
    start_dir: PathBuf,
    /// The scene file's migration warnings, made once at load (decision 0696).
    load_warnings: Vec<crate::error::Diagnostic>,
    /// Shared with the run condition every system carries (decision 0633).
    marks: Arc<ProfileMarks>,
    /// The schedule's systems in the order their conditions were numbered, and the module
    /// that added each (`core` for built-ins).
    system_keys: Vec<SystemKey>,
    system_owners: Vec<&'static str>,
    /// Off (`None`) unless a session asked; boxed so a `Sim` that never profiles stays small.
    profile: Option<Box<Profiler>>,
    /// Scene changes wait for the host instead of loading inside [`Sim::step`] (decision 0552).
    hold_changes: bool,
    /// The change the last step left for [`Sim::finish_scene_change`]: the path as asked and
    /// the file it resolves to.
    held: Option<(String, PathBuf)>,
    /// A world built on another thread (decision 0909): what it is for and its thread.
    building: Option<Pending>,
    /// The result of the last restore built on another thread, until its starter takes it
    /// ([`Sim::take_restore_result`]), whoever committed it.
    restored: Option<Result<()>>,
}

/// What a world build under way will become when it is committed.
enum PendingKind {
    /// The held scene change: the path as asked and the file.
    Change { path: String, file: PathBuf },
    /// A restore into `dir` (the snapshot's scene folder).
    Restore { snap: Arc<SimSnapshot>, dir: PathBuf },
    /// A restore of a snapshot the build thread reads first (decision 0919).
    ReadRestore,
}

struct Pending {
    kind: PendingKind,
    thread: crate::build::BuildThread,
}

/// A schedule and what the profiler knows of its systems (see the fields of [`Sim`]).
pub(crate) struct NewSchedule {
    schedule: Schedule,
    keys: Vec<SystemKey>,
    owners: Vec<&'static str>,
    marks: Arc<ProfileMarks>,
}

impl NewSchedule {
    /// The schedule: stages in order with the engine's sets chained inside them (decision 0889),
    /// built-in systems, then each module's systems, then the game's systems that name no place
    /// put after the engine's sets of their stage. Every system gets one more run condition,
    /// the profiler's mark (decision 0633): it answers `true` and, while profiling is off,
    /// does nothing else.
    fn new(modules: &Modules) -> Self {
        let mut schedule = Schedule::default();
        schedule.set_executor(SingleThreadedExecutor::new());
        schedule.configure_sets(
            (
                Stage::Input,
                Stage::Script,
                Stage::Logic,
                Stage::Physics,
                Stage::Effects,
                Stage::End,
            )
                .chain(),
        );
        crate::sets::order_engine_sets(&mut schedule);
        add_builtin_systems(&mut schedule);
        let mut keys: Vec<SystemKey> = Vec::new();
        let mut owners: Vec<&'static str> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        let mut claim = |schedule: &Schedule, owner: &'static str| {
            for (k, _, _) in schedule.graph().systems.iter() {
                if seen.insert(k) {
                    keys.push(k);
                    owners.push(owner);
                }
            }
        };
        claim(&schedule, "core");
        for m in modules.iter() {
            m.add_systems(&mut schedule);
            claim(&schedule, m.name());
        }
        crate::sets::place_free_systems(&mut schedule);
        // One stamp per system plus one for the Sim's own work after the schedule.
        let marks = Arc::new(ProfileMarks::new(keys.len() + 1));
        let systems = &mut schedule.graph_mut().systems;
        for (i, key) in keys.iter().enumerate() {
            if let Some(conditions) = systems.get_conditions_mut(*key) {
                let mark = ProfileMarks::condition(&marks, i as u32);
                conditions.push(ConditionWithAccess::new(Box::new(IntoSystem::into_system(mark))));
            }
        }
        Self {
            schedule,
            keys,
            owners,
            marks,
        }
    }

    /// [`NewSchedule::new`], set up for `world` (decision 1005): every system's parameters and
    /// queries, the run order. Else the world's first tick does it. `None` when it cannot be
    /// built: that first tick then fails with the same message as ever.
    fn ready(modules: &Modules, world: &mut World) -> Option<Self> {
        let mut new = Self::new(modules);
        new.schedule.initialize(world).ok()?;
        Some(new)
    }
}

/// A world built to replace the running one, with its schedule set up for it where the world
/// was built (decision 1005).
pub(crate) struct NewWorld {
    world: World,
    schedule: Option<NewSchedule>,
}

impl NewWorld {
    pub(crate) fn new(parts: &BuildParts<'_>, mut world: World) -> Self {
        let schedule = if parts.cancelled() {
            None
        } else {
            NewSchedule::ready(parts.modules, &mut world)
        };
        Self { world, schedule }
    }
}

/// What [`Sim::poll_build`] committed.
#[derive(Debug)]
pub enum BuildDone {
    /// The held scene change is done (or failed, which its `scene_change_failed` event says),
    /// with the rest of the tick that asked.
    SceneChange,
    /// A restore ended: `Ok` when the snapshot's world now runs, else the world is unchanged.
    Restore(Result<()>),
}

impl Sim {
    /// Loads scene text with only the built-in systems, seeded with `seed`.
    pub fn from_text(text: &str, file: Option<&str>, registry: Registry, seed: u64) -> Result<Self> {
        let mut sim = Self {
            world: World::new(),
            schedule: Schedule::default(),
            registry: Arc::new(registry),
            modules: Arc::new(Vec::new()),
            scene_dir: PathBuf::new(),
            start_dir: PathBuf::new(),
            load_warnings: Vec::new(),
            marks: Arc::new(ProfileMarks::new(0)),
            system_keys: Vec::new(),
            system_owners: Vec::new(),
            profile: None,
            hold_changes: false,
            held: None,
            building: None,
            restored: None,
        };
        (sim.world, sim.load_warnings) = sim.new_world(text, file, SimRng::new(seed), SimClock::default())?;
        sim.rebuild_schedule();
        Ok(sim)
    }

    /// Loads scene text with `modules` (input, physics, audio...). Relative asset paths
    /// resolve against `scene_dir`.
    pub fn with_modules(
        text: &str,
        file: Option<&str>,
        seed: u64,
        modules: Modules,
        scene_dir: PathBuf,
    ) -> Result<Self> {
        let mut registry = registry_with(&modules);
        if !registry.problems().is_empty() {
            return Err(Errors(registry.problems().to_vec()));
        }
        // The game's declared components (decision 0365), from its `components.json`.
        let game = crate::game_data::GameTypes::for_dir(&scene_dir, |n| registry.get(n).is_some())?;
        registry.set_game(game);
        let mut sim = Self {
            world: World::new(),
            schedule: Schedule::default(),
            registry: Arc::new(registry),
            modules,
            // Two copies of one short path: the running folder moves with scene changes.
            start_dir: scene_dir.clone(),
            scene_dir,
            load_warnings: Vec::new(),
            marks: Arc::new(ProfileMarks::new(0)),
            system_keys: Vec::new(),
            system_owners: Vec::new(),
            profile: None,
            hold_changes: false,
            held: None,
            building: None,
            restored: None,
        };
        (sim.world, sim.load_warnings) = sim.new_world(text, file, SimRng::new(seed), SimClock::default())?;
        sim.rebuild_schedule();
        Ok(sim)
    }

    /// The scene's world and its migration warnings.
    fn new_world(
        &self,
        text: &str,
        file: Option<&str>,
        rng: SimRng,
        clock: SimClock,
    ) -> Result<(World, Vec<crate::error::Diagnostic>)> {
        let mut warnings = Vec::new();
        let world = self.world_from(file, rng, clock, |world| {
            warnings = scene::load_warning(text, file, &self.registry, world)?;
            Ok(())
        })?;
        Ok((world, warnings))
    }

    /// Warnings from loading the scene file: old names or an older version read through
    /// the migration steps (decision 0696). Empty for an up-to-date file.
    pub fn load_warnings(&self) -> &[crate::error::Diagnostic] {
        &self.load_warnings
    }

    fn world_from(
        &self,
        file: Option<&str>,
        rng: SimRng,
        clock: SimClock,
        load: impl FnOnce(&mut World) -> Result<()>,
    ) -> Result<World> {
        world_from(&self.parts(), file, rng, clock, load)
    }

    /// What a world build reads from this simulation, borrowed (no build runs elsewhere).
    fn parts(&self) -> BuildParts<'_> {
        BuildParts {
            registry: &self.registry,
            modules: &self.modules,
            dir: &self.scene_dir,
            cancel: None,
        }
    }

    /// Builds the schedule again and numbers its systems for the profiler.
    fn rebuild_schedule(&mut self) {
        self.use_schedule(NewSchedule::new(&self.modules));
    }

    /// Puts `new` in place of the running schedule.
    fn use_schedule(&mut self, new: NewSchedule) {
        // The marks hold one time stamp per system, so a new schedule gets new marks; whether
        // profiling is on carries over.
        crate::profile::switch(&new.marks, self.marks.is_on());
        self.marks = new.marks;
        self.schedule = new.schedule;
        self.system_keys = new.keys;
        self.system_owners = new.owners;
        if let Some(p) = self.profile.as_mut() {
            p.schedule_rebuilt();
        }
    }

    /// Replaces the world's contents with `text` (a scene), keeping the tick counter, the
    /// RNG state and the event log, so a live session can be edited and keep running
    /// deterministically. On error the current world is left unchanged.
    pub fn reload(&mut self, text: &str) -> Result<()> {
        self.reload_with(|world, registry| scene::load(text, None, registry, world))
    }

    /// [`Sim::reload`] from a scene already in memory: the same world as reloading its text,
    /// without writing and reading that text. Problems carry no line numbers.
    pub fn reload_scene(&mut self, scene: &scene::Scene) -> Result<()> {
        self.reload_with(|world, registry| scene::instantiate(scene::validate(scene, registry, None)?, world))
    }

    /// Builds a new world with `load`, keeping tick, RNG and event log. The new world is an
    /// edit of the old one, so entities whose off state differs get their `onEnable` /
    /// `onDisable` (decision 0342). A scene change goes through [`Sim::commit_change`].
    fn reload_with(&mut self, load: impl FnOnce(&mut World, &Registry) -> Result<()>) -> Result<()> {
        let rng = *self.world.resource::<SimRng>();
        let clock = *self.world.resource::<SimClock>();
        let before = crate::active::off_states(&mut self.world);
        let mut world = self.world_from(None, rng, clock, |world| load(world, &self.registry))?;
        crate::active::record_reload(&mut world, &before);
        world.insert_resource(self.world.resource::<EventLog>().clone());
        self.world = world;
        // Systems cache state per world, so a new world needs a fresh schedule.
        self.rebuild_schedule();
        Ok(())
    }

    /// A complete copy of the current state (see [`Sim::restore`]).
    pub fn save_state(&mut self) -> SimSnapshot {
        let mut modules: std::collections::BTreeMap<&'static str, Vec<u8>> = self
            .modules
            .iter()
            .filter_map(|m| m.save(&self.world).map(|b| (m.name(), b)))
            .collect();
        modules.extend(self.folder_note().map(|b| (SCENE_FOLDER, b)));
        SimSnapshot {
            scene: self.snapshot().to_text(),
            tick: self.tick(),
            rng: self.world.resource::<SimRng>().state(),
            modules,
        }
    }

    /// Returns to a snapshot taken with [`Sim::save_state`]. Continuing from here gives the
    /// same results as continuing from the moment the snapshot was taken.
    /// The scene folder is the one the snapshot names (decision 0888), else the start folder.
    pub fn restore(&mut self, snap: &SimSnapshot) -> Result<()> {
        self.restore_from(snap, None)
    }

    /// [`Sim::restore`] with the snapshot's scene already parsed (decision 1004): `scene` is
    /// loaded and `snap.scene` is not read, so a loaded save is not written to text and
    /// parsed again.
    pub fn restore_parsed(&mut self, snap: &SimSnapshot, scene: Scene) -> Result<()> {
        self.restore_from(snap, Some(scene))
    }

    fn restore_from(&mut self, snap: &SimSnapshot, scene: Option<Scene>) -> Result<()> {
        // A build under way is finished first, so the restore lands on the world it made.
        self.finish_build();
        let dir = self.snapshot_dir(snap);
        let parts = BuildParts {
            dir: &dir,
            ..self.parts()
        };
        let world = snapshot_world(&parts, snap, scene)?;
        self.commit_restore(world, snap.tick, dir);
        Ok(())
    }

    /// The scene folder a snapshot names (decision 0888), else the start folder.
    fn snapshot_dir(&self, snap: &SimSnapshot) -> PathBuf {
        snapshot_dir(&self.start_dir, snap)
    }

    /// Puts a snapshot's built world in place: the events of the ticks left behind go
    /// (decision 0367), the folder is the snapshot's, the schedule is new.
    fn commit_restore(&mut self, new: NewWorld, tick: u64, dir: PathBuf) {
        let NewWorld { mut world, schedule } = new;
        let mut log = self
            .world
            .get_resource_mut::<EventLog>()
            .map(|mut l| std::mem::take(&mut *l))
            .unwrap_or_default();
        log.rewind(tick);
        world.insert_resource(log);
        self.world = world;
        self.scene_dir = dir;
        self.use_schedule(schedule.unwrap_or_else(|| NewSchedule::new(&self.modules)));
    }

    /// The scene folder for a snapshot's bytes, when it is not the start folder (decision
    /// 0888): its words relative to the start folder, joined by `/` so a save moves between
    /// systems. A folder on another root is written whole.
    fn folder_note(&self) -> Option<Vec<u8>> {
        let start = engine_host::files::normalize(&self.start_dir);
        let dir = engine_host::files::normalize(&self.scene_dir);
        if start == dir {
            return None;
        }
        let a: Vec<_> = start.components().collect();
        let b: Vec<_> = dir.components().collect();
        let same = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
        let rel = if same == 0 {
            dir.to_string_lossy().into_owned()
        } else {
            let up = std::iter::repeat_n("..".to_string(), a.len() - same);
            let down = b[same..]
                .iter()
                .map(|c| c.as_os_str().to_string_lossy().into_owned());
            up.chain(down).collect::<Vec<_>>().join("/")
        };
        Some(rel.into_bytes())
    }

    /// A rollback checkpoint of the current state (decision 0567): what [`Sim::capture_state`]
    /// copies, with each module's [`crate::Module::checkpoint`] bytes. No scene text.
    pub fn checkpoint(&mut self) -> Checkpoint {
        let modules = self
            .modules
            .iter()
            .filter_map(|m| m.checkpoint(&self.world).map(|b| (m.name(), b)))
            .collect();
        Checkpoint {
            capture: self.capture(),
            tick: self.tick(),
            rng: self.world.resource::<SimRng>().state(),
            modules,
            // One short path per checkpoint: a rewind must find the folder it was taken in.
            scene_dir: self.scene_dir.clone(),
        }
    }

    /// Returns to a checkpoint of this run taken at this tick or earlier (decision 0567),
    /// like [`Sim::restore`] without scene text: the values are copied back with each type's
    /// own `Clone`, so nothing is written, parsed or made canonical again, and the checkpoint
    /// can be used again (a rollback may return to the same tick twice). Modules start on the
    /// new world and take their checkpoint bytes ([`crate::Module::rewind`]); the schedule is
    /// built again because systems keep state per world. Events of later ticks are dropped
    /// from the log. When the checkpoint cannot be put back the current world is left as it
    /// was.
    pub fn rewind(&mut self, c: &Checkpoint) -> Result<()> {
        // The folder it was taken in (decision 0888), the running one back if it fails.
        let old_dir = std::mem::replace(&mut self.scene_dir, c.scene_dir.clone());
        let registry = &self.registry;
        let built = self.world_from(None, SimRng::new(c.rng), SimClock { tick: c.tick }, |world| {
            c.capture.insert_into(world, registry)
        });
        let mut world = match built {
            Ok(w) => w,
            Err(e) => {
                self.scene_dir = old_dir;
                return Err(e);
            }
        };
        for m in self.modules.iter() {
            if let Some(bytes) = c.modules.get(m.name())
                && let Err(e) = m.rewind(&mut self.world, &mut world, bytes)
            {
                self.scene_dir = old_dir;
                return Err(e);
            }
        }
        // The old world is dropped next, so its log is moved, not copied (it may hold
        // thousands of events and a rollback restores many times a second).
        let mut log = self
            .world
            .get_resource_mut::<EventLog>()
            .map(|mut l| std::mem::take(&mut *l))
            .unwrap_or_default();
        log.rewind(c.tick);
        world.insert_resource(log);
        self.world = world;
        self.rebuild_schedule();
        Ok(())
    }

    /// Asset hot reload (decision 0540): every module reads again what `changed` touches,
    /// then the batch is recorded in [`crate::reload::AssetReloads`] for hosts (renderer,
    /// sound player). Components, tick, RNG and the event log are kept; a module whose file
    /// fails keeps the old version and its errors are returned (the other modules still
    /// reload). Call between ticks only.
    pub fn reload_assets(&mut self, changed: &crate::reload::AssetChanges) -> Vec<crate::Diagnostic> {
        let mut problems = Vec::new();
        if changed.is_empty() {
            return problems;
        }
        for m in self.modules.iter() {
            if let Err(e) = m.reload_assets(&mut self.world, changed) {
                problems.extend(e.0);
            }
        }
        self.world
            .insert_resource(crate::reload::AssetReloads::next(changed));
        problems
    }

    /// The type registry this simulation was built with.
    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    /// The modules in the order they run.
    pub fn modules(&self) -> &Modules {
        &self.modules
    }

    /// Marks the world as one of several machines that must stay identical (lockstep
    /// shared play, decision 0890) and runs every module's [`crate::Module::check_shared`],
    /// collecting all their problems. Call it before the first shared tick and again after
    /// a restore; the lockstep frames of `engine-net` call it on their first frame.
    pub fn begin_shared(&mut self) -> Result<()> {
        self.world.insert_resource(crate::module::SharedPlay);
        let mut problems = Vec::new();
        for m in self.modules.iter() {
            if let Err(e) = m.check_shared(&mut self.world) {
                problems.extend(e.0);
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(Errors(problems))
        }
    }

    /// Runs one fixed tick: every system of every module in stage order.
    pub fn step(&mut self) {
        // A world being built elsewhere is waited for and put in place first (decision 0909),
        // and a change a host left waiting is finished (reading its file here), so a caller
        // that never finishes them still gets every tick in the same order.
        self.finish_build();
        if self.held.is_some() {
            self.finish_scene_change(None);
        }
        // One branch while off; the profile never feeds the simulation (decision 0633).
        let profiling = self.profile.as_ref().is_some_and(|p| p.is_on());
        if profiling {
            self.profile_begin();
        }
        self.schedule.run(&mut self.world);
        if profiling {
            self.marks.mark(self.system_keys.len() as u32);
        }
        let request = self.take_change_request();
        if self.hold_changes && request.is_some() {
            // The rest of this tick (the change, adds, cells) runs in `finish_scene_change`.
            self.held = request;
        } else {
            if let Some((path, file)) = request {
                let text = read_scene(&file);
                self.change_scene(path, &file, text);
            }
            self.after_change();
        }
        if profiling {
            self.profile_end();
        }
    }

    /// The end of a tick after its scene change: adds and removals, world cells, trackers.
    fn after_change(&mut self) {
        self.compose();
        crate::cells::stream(&mut self.world, &self.registry, &self.modules, &self.scene_dir);
        // bevy_ecs records every removed component (resources are entities, so taking a
        // resource out counts) until trackers are cleared; a bevy App does this once per
        // frame. Without it that record grows every tick forever (decision 0032). Nothing in
        // the engine reads removal records, so this does not change behavior or hashes.
        self.world.clear_trackers();
    }

    /// Lets a host load the next scene without freezing its frames (decision 0552). While on,
    /// a tick that asks for a [`SceneChange`] ends before the change: the host reads the file
    /// (off its frame), then calls [`Sim::finish_scene_change`] before the next tick. The
    /// change still happens after the tick that asked, so every tick computes what it would
    /// have computed without holding. Off by default (headless runs and tests).
    pub fn hold_scene_changes(&mut self, on: bool) {
        self.hold_changes = on;
    }

    /// The scene file a held change will load, when the last tick left one.
    pub fn held_scene_change(&self) -> Option<&Path> {
        self.held.as_ref().map(|(_, file)| file.as_path())
    }

    /// Finishes the tick that left a held change: loads the scene from `text` (the file's
    /// contents, or the reason it could not be read), or reads the file itself when `text` is
    /// `None`; then the rest of that tick. Does nothing when no change is held. Builds the new
    /// world on this thread; [`Sim::begin_scene_change`] builds it on another.
    pub fn finish_scene_change(&mut self, text: Option<std::result::Result<String, String>>) {
        let Some((path, file)) = self.held.take() else {
            return;
        };
        let text = text.unwrap_or_else(|| read_scene(&file));
        self.change_scene(path, &file, text);
        self.after_change();
    }

    /// Starts building the held change's world on a thread of its own (decision 0909) from
    /// `text` (the file's contents or why it could not be read; `None` reads it on that
    /// thread).
    /// Returns false when no change is held. Until [`Sim::poll_build`] commits it, run no tick
    /// ([`Sim::step`] would wait for it) and change nothing a module's `carry_over` reads
    /// except by queueing input. Every tick computes what it would have computed without it.
    pub fn begin_scene_change(&mut self, text: Option<std::result::Result<String, String>>) -> bool {
        let Some((path, file)) = self.held.take() else {
            return false;
        };
        // A restore still under way goes first, so this change starts from its world.
        self.finish_build();
        // The new scene's folder is the base for its relative paths while it loads (decision
        // 0176); the running one is untouched until the commit. One short path, owned by the
        // build (a file with no folder keeps the running one).
        let dir = file
            .parent()
            .map_or_else(|| self.scene_dir.clone(), Path::to_path_buf);
        let source = match text {
            Some(text) => crate::build::Source::Text(text),
            // Read on the build thread; one short path for it, one for the commit.
            None => crate::build::Source::File(file.clone()),
        };
        let build = self.scene_build(dir, source);
        self.building = Some(Pending {
            kind: PendingKind::Change { path, file },
            thread: crate::build::BuildThread::start(build),
        });
        true
    }

    /// Starts building a snapshot's world on a thread of its own (decision 0909): what
    /// [`Sim::restore`] does, with its result from [`Sim::poll_build`] as
    /// [`BuildDone::Restore`]. Run no tick until then.
    pub fn begin_restore(&mut self, snap: Arc<SimSnapshot>) {
        self.finish_build();
        let dir = self.snapshot_dir(&snap);
        // Two owners of one snapshot (the build reads it, and a step that has to finish the
        // restore itself still has it) and of its folder (one short path each).
        let build = self.scene_build(dir.clone(), crate::build::Source::Snapshot(Arc::clone(&snap)));
        self.building = Some(Pending {
            kind: PendingKind::Restore { snap, dir },
            thread: crate::build::BuildThread::start(build),
        });
    }

    /// [`Sim::begin_restore`] for a snapshot not read yet (decision 0919): `read` runs on the
    /// build thread first (a save host reads and migrates its file there), then the world is
    /// built as for [`Sim::begin_restore`]. A failed read is the restore's result
    /// ([`Sim::take_restore_result`]) and leaves the world as it is. Run no tick until
    /// [`Sim::poll_build`] has committed it.
    pub fn begin_restore_read(&mut self, read: crate::build::ReadSnapshot) {
        self.begin_restore_parsed(Box::new(move || read().map(|snap| (snap, None))));
    }

    /// [`Sim::begin_restore_read`] for a reader that gives the parsed scene too, as
    /// [`Sim::restore_parsed`] takes it (decision 1004).
    pub fn begin_restore_parsed(&mut self, read: crate::build::ReadParsed) {
        self.finish_build();
        // One short path for the build: the snapshot's folder is found from it there.
        let start = self.start_dir.clone(); // a folder path, for the build thread
        let build = self.scene_build(start.clone(), crate::build::Source::Read { read, start }); // the same path twice
        self.building = Some(Pending {
            kind: PendingKind::ReadRestore,
            thread: crate::build::BuildThread::start(build),
        });
    }

    /// The owned parts of a build into `dir` with this world's tick and random state.
    fn scene_build(&self, dir: PathBuf, source: crate::build::Source) -> crate::build::SceneBuild {
        crate::build::SceneBuild {
            registry: Arc::clone(&self.registry), // shared, read-only
            modules: Arc::clone(&self.modules),   // shared, read-only
            dir,
            rng: *self.world.resource::<SimRng>(),
            clock: *self.world.resource::<SimClock>(),
            source,
            cancel: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        }
    }

    /// The result of the last restore begun with [`Sim::begin_restore`] once it was committed
    /// (by [`Sim::poll_build`], [`Sim::finish_build`] or a step), taken once.
    pub fn take_restore_result(&mut self) -> Option<Result<()>> {
        self.restored.take()
    }

    /// Whether a world is being built on another thread (run no tick).
    pub fn building(&self) -> bool {
        self.building.is_some()
    }

    /// Commits a world build once it has ended (decision 0909); `None` while it runs or when
    /// none was started. Never waits. A panic in an init panics again here.
    pub fn poll_build(&mut self) -> Option<BuildDone> {
        if !self.building.as_ref().is_some_and(|p| p.thread.is_done()) {
            return None;
        }
        self.finish_build()
    }

    /// Waits for a world build under way and commits it; `None` when there is none.
    pub fn finish_build(&mut self) -> Option<BuildDone> {
        let pending = self.building.take()?;
        let outcome = pending.thread.join();
        Some(self.commit_build(pending.kind, outcome))
    }

    /// Stops a world build under way (a closing window), waits for the init it is in and
    /// drops what it made. A scene change is held again, so a later step still makes it; a
    /// restore is dropped and the world stays as it is.
    pub fn drop_build(&mut self) {
        let Some(pending) = self.building.take() else {
            return;
        };
        pending.thread.cancel();
        if let PendingKind::Change { path, file } = pending.kind {
            self.held = Some((path, file));
        }
    }

    fn commit_build(&mut self, kind: PendingKind, outcome: crate::build::Outcome) -> BuildDone {
        use crate::build::Outcome;
        match kind {
            PendingKind::Change { path, file } => {
                let dir = file.parent().map(Path::to_path_buf);
                let result = match outcome {
                    Outcome::Built(world) | Outcome::Restored { world, .. } => Ok(*world),
                    Outcome::ReadFailed(e) => Err(e),
                    Outcome::Failed(e) => Err(e.to_string()),
                    // Not asked for here; build it on this thread instead.
                    Outcome::Cancelled => {
                        self.held = Some((path, file));
                        self.finish_scene_change(None);
                        return BuildDone::SceneChange;
                    }
                };
                self.commit_change(path, dir, result);
                self.after_change();
                BuildDone::SceneChange
            }
            PendingKind::Restore { snap, dir } => {
                let result = match outcome {
                    Outcome::Built(world) => {
                        self.commit_restore(*world, snap.tick, dir);
                        Ok(())
                    }
                    Outcome::Restored { world, tick, dir } => {
                        self.commit_restore(*world, tick, dir);
                        Ok(())
                    }
                    Outcome::Failed(e) => Err(e),
                    Outcome::ReadFailed(_) | Outcome::Cancelled => {
                        let parts = BuildParts {
                            dir: &dir,
                            ..self.parts()
                        };
                        let world = snapshot_world(&parts, &snap, None);
                        world.map(|w| self.commit_restore(w, snap.tick, dir))
                    }
                };
                // A copy for the starter, who may not be the one that committed (a rare
                // failure's few diagnostics).
                self.restored = Some(result.clone());
                BuildDone::Restore(result)
            }
            PendingKind::ReadRestore => {
                let result = match outcome {
                    Outcome::Restored { world, tick, dir } => {
                        self.commit_restore(*world, tick, dir);
                        Ok(())
                    }
                    Outcome::Failed(e) => Err(e),
                    // Nothing was read that could be built here: the world stays.
                    Outcome::Built(_) | Outcome::ReadFailed(_) | Outcome::Cancelled => Err(Errors::from(
                        crate::Diagnostic::error(
                            "sim.restore_stopped",
                            "the restore was stopped before it finished",
                        )
                        .fix("ask again"),
                    )),
                };
                // A copy for the starter, as above.
                self.restored = Some(result.clone());
                BuildDone::Restore(result)
            }
        }
    }

    /// Turns profiling on (decision 0633), starting a new profile with `settings`. Changes no
    /// simulation state.
    pub fn profile_start(&mut self, settings: ProfileSettings) {
        let dt = self
            .world
            .get_resource::<crate::builtin::FixedStep>()
            .map_or(crate::builtin::DEFAULT_DT, |s| s.dt);
        self.profile = Some(Box::new(Profiler::new(settings, f64::from(dt) * 1000.0)));
        crate::profile::switch(&self.marks, true);
    }

    /// Stops recording; what was recorded stays readable with [`Sim::profile`].
    pub fn profile_stop(&mut self) {
        crate::profile::switch(&self.marks, false);
        if let Some(p) = self.profile.as_mut() {
            p.set_on(false);
        }
    }

    /// The recorded profile, if profiling was ever started.
    pub fn profile(&self) -> Option<&Profiler> {
        self.profile.as_deref()
    }

    /// The recorded profile, for a window to add its frames.
    pub fn profile_mut(&mut self) -> Option<&mut Profiler> {
        self.profile.as_deref_mut()
    }

    fn profile_begin(&mut self) {
        if let Some(p) = self.profile.as_mut() {
            p.begin(&self.marks);
        }
    }

    fn profile_end(&mut self) {
        let tick = self.tick();
        let (schedule, keys, owners) = (&self.schedule, &self.system_keys, &self.system_owners);
        if let Some(p) = self.profile.as_mut() {
            p.end(&self.marks, tick, || system_names(schedule, keys, owners));
        }
    }

    /// The [`SceneChange`] a system left this tick, emptied: the path as asked and the file it
    /// resolves to (relative paths against the running scene's folder).
    fn take_change_request(&mut self) -> Option<(String, PathBuf)> {
        let path = self
            .world
            .get_resource_mut::<SceneChange>()
            .map(|mut c| std::mem::take(&mut c.path))?;
        if path.is_empty() {
            return None;
        }
        let p = Path::new(&path);
        let file = if p.is_absolute() {
            p.to_path_buf()
        } else {
            self.scene_dir.join(p)
        };
        Some((path, file))
    }

    /// Honours a [`SceneChange`] a system left this tick (decision 0176): loads that scene in
    /// place of the running one, as [`Sim::reload`] does (tick, RNG and event log kept), and
    /// makes its folder the new base for relative asset paths. A file that cannot be read or
    /// loaded leaves the world as it was and records a `scene_change_failed` event.
    ///
    /// The old world's [`GameState`](crate::compose::GameState) and this tick's add requests
    /// go into the new world (decision 0348); a failed change puts them back.
    fn change_scene(&mut self, path: String, file: &Path, text: std::result::Result<String, String>) {
        let dir = file.parent().map(Path::to_path_buf);
        let built = text.and_then(|text| {
            let parts = BuildParts {
                dir: dir.as_deref().unwrap_or(&self.scene_dir),
                ..self.parts()
            };
            let (rng, clock) = (
                *self.world.resource::<SimRng>(),
                *self.world.resource::<SimClock>(),
            );
            world_from(&parts, None, rng, clock, |world| {
                scene::load(&text, None, &self.registry, world)
            })
            .map(|world| NewWorld::new(&parts, world))
            .map_err(|e| e.to_string())
        });
        self.commit_change(path, dir, built);
    }

    /// Puts a changed-to scene's world in place (or records why it failed): the old world's
    /// [`GameState`](crate::compose::GameState) and this tick's add requests go into the new
    /// world (decision 0348), each module carries over what belongs to the play session, and
    /// tick, RNG and event log are kept. The new folder is the base for relative paths.
    fn commit_change(
        &mut self,
        path: String,
        dir: Option<PathBuf>,
        built: std::result::Result<NewWorld, String>,
    ) {
        // Taken out (not copied) so a failed change can put them back unchanged.
        let carried = crate::compose::take_carried(&mut self.world);
        match built {
            Ok(NewWorld { mut world, schedule }) => {
                for m in self.modules.iter() {
                    m.carry_over(&mut self.world, &mut world);
                }
                world.insert_resource(self.world.resource::<EventLog>().clone());
                self.world = world;
                if let Some(dir) = dir {
                    self.scene_dir = dir;
                }
                // Systems cache state per world, so a new world needs a fresh schedule.
                self.use_schedule(schedule.unwrap_or_else(|| NewSchedule::new(&self.modules)));
                crate::compose::carry_into(&mut self.world, carried);
            }
            Err(error) => {
                crate::compose::put_back(&mut self.world, carried);
                let tick = self.tick();
                self.world.resource_mut::<EventLog>().push(
                    tick,
                    "scene_change_failed",
                    None,
                    None,
                    serde_json::json!({ "path": path, "error": error }),
                );
            }
        }
    }

    /// Honours the [`SceneRemove`](crate::compose::SceneRemove) and
    /// [`SceneAdd`](crate::compose::SceneAdd) requests a system left this tick (decision
    /// 0349), after any scene change: removals first, then adds in order. Relative paths
    /// resolve against the running scene's folder.
    fn compose(&mut self) {
        let pending = self
            .world
            .get_resource::<crate::compose::SceneRemove>()
            .is_some_and(|r| !r.tags.is_empty())
            || self
                .world
                .get_resource::<crate::compose::SceneAdd>()
                .is_some_and(|a| !a.list.is_empty());
        if pending {
            crate::compose::apply_requests(&mut self.world, &self.registry, &self.modules, &self.scene_dir);
        }
    }

    /// Runs `ticks` ticks.
    pub fn run(&mut self, ticks: u64) {
        for _ in 0..ticks {
            self.step();
        }
    }

    /// Ticks run so far.
    pub fn tick(&self) -> u64 {
        self.world.resource::<SimClock>().tick
    }

    /// Events recorded so far (collisions, jumps, sounds...).
    pub fn events(&self) -> &EventLog {
        self.world.resource::<EventLog>()
    }

    /// Current state as a canonical scene.
    pub fn snapshot(&mut self) -> scene::Scene {
        scene::extract(&mut self.world, &self.registry)
    }

    /// A copy of the current state for saving without holding up the tick: cheap here,
    /// then [`scene::Capture::into_scene`] (the slow part) can run on another thread with
    /// a shared [`Registry`]. Gives the same scene as [`Sim::snapshot`].
    pub fn capture(&mut self) -> scene::Capture {
        scene::capture(&mut self.world, &self.registry)
    }

    /// Everything [`Sim::save_state`] keeps, copied cheaply on the main thread (component
    /// and resource copies, tick, RNG, module bytes) so the slow part, scene text, can be
    /// built elsewhere with [`StateCapture::into_snapshot`]. Used by saves (decision 0076).
    pub fn capture_state(&mut self) -> StateCapture {
        let mut modules: std::collections::BTreeMap<&'static str, SavedState> = self
            .modules
            .iter()
            .filter_map(|m| m.save_later(&self.world).map(|b| (m.name(), b)))
            .collect();
        modules.extend(self.folder_note().map(|b| (SCENE_FOLDER, SavedState::Bytes(b))));
        StateCapture {
            capture: self.capture(),
            tick: self.tick(),
            rng: self.world.resource::<SimRng>().state(),
            modules,
        }
    }

    /// SHA-256 (hex) of all simulation state: the canonical scene text plus the tick
    /// counter and RNG state.
    pub fn state_hash(&mut self) -> String {
        let text = self.snapshot().to_text();
        self.hash_text(&text, true)
    }

    /// [`Sim::state_hash`] without the tick counter (decision 0354): equal for two worlds that
    /// hold the same entities, resources and RNG state but were reached in a different number
    /// of ticks, for example by a script and by a Rust module. `state_hash` keeps its meaning.
    pub fn content_hash(&mut self) -> String {
        let text = self.snapshot().to_text();
        self.hash_text(&text, false)
    }

    /// The schedule's systems in the order they run, named as the profiler names them
    /// (`owner:stage#n`, then bevy's name when bevy keeps names). Empty before the first tick
    /// builds the schedule.
    pub fn system_order(&self) -> Vec<String> {
        let mut table = system_names(&self.schedule, &self.system_keys, &self.system_owners);
        table
            .order
            .iter()
            .filter_map(|&i| table.names.get_mut(i as usize).map(std::mem::take))
            .collect()
    }

    /// `(state_hash, content_hash)` from one snapshot: the scene text is the costly part, so
    /// an answer that reports both builds it once.
    pub fn hashes(&mut self) -> (String, String) {
        let text = self.snapshot().to_text();
        let rng = self.world.resource::<SimRng>().state();
        // Both hashes start with the same scene text, often megabytes: it goes through
        // SHA-256 once and the hasher's state (about a hundred bytes) is copied for the
        // second, which then only takes its short tail.
        let body = text_hasher(&text);
        (
            finish_state_hash(body.clone(), Some(self.tick()), rng),
            finish_state_hash(body, None, rng),
        )
    }

    fn hash_text(&self, text: &str, with_tick: bool) -> String {
        let tick = with_tick.then(|| self.tick());
        hash_state_text(text, tick, self.world.resource::<SimRng>().state())
    }
}

/// The state hash of scene text, tick (`None`: the content hash) and RNG state.
fn hash_state_text(text: &str, tick: Option<u64>, rng: u64) -> String {
    finish_state_hash(text_hasher(text), tick, rng)
}

/// A SHA-256 state that has taken the scene text, the shared start of every state hash.
fn text_hasher(text: &str) -> Sha256 {
    let mut h = Sha256::new();
    h.update(text.as_bytes());
    h
}

/// The state hash from a hasher that has taken the scene text: adds tick and RNG state.
fn finish_state_hash(mut h: Sha256, tick: Option<u64>, rng: u64) -> String {
    // Fed in two pieces; SHA-256 sees the same bytes as the one "tick=..\nrng=..\n" piece it
    // was always given, so pinned state hashes do not move.
    if let Some(tick) = tick {
        h.update(format!("tick={tick}\n").as_bytes());
    }
    h.update(format!("rng={rng}\n").as_bytes());
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// What a world build reads: the registry, the modules, the new world's scene folder and,
/// off the ticking thread, the flag that stops it between inits (decision 0909).
pub(crate) struct BuildParts<'a> {
    pub registry: &'a Registry,
    pub modules: &'a Modules,
    pub dir: &'a Path,
    pub cancel: Option<&'a std::sync::atomic::AtomicBool>,
}

impl BuildParts<'_> {
    fn cancelled(&self) -> bool {
        self.cancel
            .is_some_and(|c| c.load(std::sync::atomic::Ordering::Relaxed))
    }
}

/// A new world: the registry's types, the scene `load` puts in, hierarchy, off states, the
/// tick and random state, the scene folder, an empty event log, the prefab files, then every
/// module's init in registration order. A set `cancel` flag stops before the next init (the
/// caller drops the half-built world).
pub(crate) fn world_from(
    parts: &BuildParts<'_>,
    file: Option<&str>,
    rng: SimRng,
    clock: SimClock,
    load: impl FnOnce(&mut World) -> Result<()>,
) -> Result<World> {
    let registry = parts.registry;
    let mut world = World::new();
    registry.init_world(&mut world);
    // Script hosts read the declarations from here (decision 0365). Not registered, so not
    // part of scene text or the state hash; absent when the game declares none.
    if !registry.game().is_empty() {
        world.insert_resource(registry.game().clone());
    }
    load(&mut world)?;
    crate::hierarchy::place_loaded(&mut world).map_err(|e| match file {
        Some(f) => e.with_file(f),
        None => e,
    })?;
    // Before modules build their state, so off entities get no body, sound or turn.
    crate::active::refresh_loaded(&mut world);
    world.insert_resource(rng);
    world.insert_resource(clock);
    world.insert_resource(SceneDir(parts.dir.to_path_buf()));
    world.insert_resource(EventLog::default());
    // Prefab files the scene may spawn (decision 0346), read before modules start.
    crate::prefab::load_set(&mut world, registry).map_err(|e| match file {
        Some(f) => e.with_file(f),
        None => e,
    })?;
    // `JobDraw` is core data; its drawing hook is present in every world.
    crate::spatial::BulkDrawHooks::add(&mut world, crate::jobdata::draw_job_data);
    for m in parts.modules.iter() {
        if parts.cancelled() {
            break;
        }
        m.init(&mut world).map_err(|e| match file {
            Some(f) => e.with_file(f),
            None => e,
        })?;
    }
    Ok(world)
}

/// The world of a snapshot before its event log: the scene, every init, then each module's
/// saved bytes (decision 0909: all of it may run off the ticking thread).
/// The scene folder `snap` names (decision 0888) against the start folder `start`, else
/// `start` itself.
pub(crate) fn snapshot_dir(start: &Path, snap: &SimSnapshot) -> PathBuf {
    match snap.modules.get(SCENE_FOLDER) {
        Some(rel) => engine_host::files::normalize(&start.join(String::from_utf8_lossy(rel).as_ref())),
        // Kept apart from the running folder, which a failed restore leaves in place.
        None => start.to_path_buf(),
    }
}

pub(crate) fn snapshot_world(
    parts: &BuildParts<'_>,
    snap: &SimSnapshot,
    parsed: Option<Scene>,
) -> Result<NewWorld> {
    let rng = SimRng::new(snap.rng);
    let clock = SimClock { tick: snap.tick };
    let mut world = world_from(parts, None, rng, clock, |world| match parsed {
        Some(scene) => scene::load_parsed(scene, parts.registry, world),
        None => scene::load_warning(&snap.scene, None, parts.registry, world).map(|_| ()),
    })?;
    for m in parts.modules.iter() {
        if let Some(bytes) = snap.modules.get(m.name()) {
            m.load(&mut world, bytes)?;
        }
    }
    Ok(NewWorld::new(parts, world))
}

/// Names, stages and run order of `keys` in a built schedule (decision 0633). A system is
/// named `module:stage#n`, its module's n-th system of that stage in run order, followed by
/// bevy's name for it when bevy keeps names (its `debug` feature, off in this workspace). Run
/// order lists condition numbers; systems the schedule adds itself (`apply_deferred`) are not
/// numbered, so their time counts for the system before them.
/// A scene file's text, or why it cannot be read (the `error` of `scene_change_failed`).
pub fn read_scene(file: &Path) -> std::result::Result<String, String> {
    engine_host::files::read_to_string(file).map_err(|e| e.to_string())
}

fn system_names(
    schedule: &Schedule,
    keys: &[SystemKey],
    owners: &[&'static str],
) -> crate::profile::SystemTable {
    let graph = schedule.graph();
    let stages = [
        Stage::Input,
        Stage::Script,
        Stage::Logic,
        Stage::Physics,
        Stage::Effects,
        Stage::End,
    ];
    let sets: Vec<_> = stages
        .iter()
        .map(|s| graph.systems_in_set(s.intern()).ok())
        .collect();
    let mut table = crate::profile::SystemTable {
        names: vec![String::new(); keys.len()],
        stages: keys
            .iter()
            .map(|k| {
                sets.iter()
                    .position(|set| set.is_some_and(|set| set.contains(k)))
                    .map_or(crate::profile::STAGE_NONE, |i| i as u8)
            })
            .collect(),
        order: Vec::with_capacity(keys.len()),
    };
    // (owner, stage) -> systems named so far.
    let mut counts: std::collections::BTreeMap<(&str, u8), u32> = std::collections::BTreeMap::new();
    if let Ok(systems) = schedule.systems() {
        for (key, system) in systems {
            let Some(i) = keys.iter().position(|k| *k == key) else {
                continue;
            };
            let owner = owners.get(i).copied().unwrap_or("?");
            let stage = table.stages[i];
            let n = counts.entry((owner, stage)).or_insert(0);
            *n += 1;
            let bevy = system.name().to_string();
            let stage_name = crate::profile::STAGE_NAMES[usize::from(stage.min(crate::profile::STAGE_NONE))];
            table.names[i] = if bevy.starts_with('<') {
                format!("{owner}:{stage_name}#{n}")
            } else {
                format!("{owner}:{stage_name}#{n} {bevy}")
            };
            table.order.push(i as u32);
        }
    }
    table
}

#[cfg(test)]
mod tests {
    use super::*;

    const STILL: &str = r#"{"format":"marionette.scene","version":1,"entities":[{"id":1,"name":"rock","components":{"Position":{"x":1.0,"y":2.0,"z":3.0}}}]}"#;

    fn still(ticks: u64) -> Sim {
        let mut s = Sim::from_text(STILL, None, crate::default_registry(), 1).unwrap();
        s.run(ticks);
        s
    }

    #[test]
    fn content_hash_leaves_out_only_the_tick() {
        let (mut a, mut b) = (still(3), still(10));
        assert_ne!(a.state_hash(), b.state_hash());
        assert_eq!(a.content_hash(), b.content_hash());
        assert_eq!(a.hashes(), (a.state_hash(), a.content_hash()));
        // A different world still differs.
        let (e, _) = crate::copy::spawn_scene_entity(&mut b.world, Some("pebble"));
        b.world.entity_mut(e).insert(crate::builtin::Position::default());
        assert_ne!(a.content_hash(), b.content_hash());
    }
}
