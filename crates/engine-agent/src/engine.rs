//! The engine as the agent runs it: core, the built-in modules (input, and those of the
//! cargo features compiled in: physics, audio, script, animation, XR gameplay, hands, job
//! TypeScript, save, navigation, tile maps, world cells, netplay) and the operation table, plus whatever a game adds.
//!
//! A game adds its own Rust modules and operations without editing the engine (decision
//! 0062):
//!
//! ```ignore
//! let engine = Engine::builder().module(MyModule).op(op("my_op", "...", false, my_op)).build()?;
//! engine_cli::main_with(engine) // or Agent::with_engine(root, read_only, engine)
//! ```

use crate::{Agent, Op, codes, write_atomic};
use engine_core::module::{Module, Modules, registry_with};
use engine_core::{Diagnostic, Errors, Registry, Sim};
use engine_input::{InputEvent, InputModule};
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::{Arc, OnceLock};

/// A built engine: its modules in a fixed order, the type registry they make, and the
/// operation table. Cheap to clone (shared).
#[derive(Clone)]
pub struct Engine(Arc<Inner>);

struct Inner {
    modules: Modules,
    registry: Registry,
    ops: Arc<Vec<Op>>,
    #[cfg(feature = "xr")]
    eye_gaze: Option<engine_xr::gaze::MakeGazeFn>,
    #[cfg(feature = "netplay")]
    sessions: Option<engine_net::MakeSessionFn>,
}

/// One slot of the module list. The script module needs the finished registry (scripts reach
/// every component by name, the game's too), so it is made in [`EngineBuilder::build`].
enum Part {
    Module(Box<dyn Module>),
    #[cfg(feature = "script")]
    Script,
    /// The development console needs the finished registry too (`res` and `set` reach every
    /// resource by name).
    #[cfg(feature = "console")]
    Console,
}

/// Collects modules and operations for an [`Engine`]. Modules run in the order added, after
/// the built-in ones; within a [`engine_core::Stage`] their systems run after the built-in
/// systems of that stage.
pub struct EngineBuilder {
    parts: Vec<Part>,
    ops: Vec<Op>,
    #[cfg(feature = "xr")]
    eye_gaze: Option<engine_xr::gaze::MakeGazeFn>,
    #[cfg(feature = "netplay")]
    sessions: Option<engine_net::MakeSessionFn>,
}

impl EngineBuilder {
    /// The built-in modules and operations compiled into this build (see the cargo features of
    /// `engine-agent`).
    pub fn standard() -> Self {
        Self {
            parts: vec![
                Part::Module(Box::new(InputModule)),
                Part::Module(Box::new(engine_settings::SettingsModule)),
                #[cfg(feature = "physics")]
                Part::Module(Box::new(engine_physics::PhysicsModule)),
                #[cfg(feature = "audio")]
                Part::Module(Box::new(engine_audio::AudioModule)),
                #[cfg(feature = "script")]
                Part::Script,
                #[cfg(feature = "anim")]
                Part::Module(Box::new(engine_anim::AnimModule)),
                #[cfg(feature = "xr")]
                Part::Module(Box::new(engine_xr::XrModule)),
                #[cfg(feature = "hands")]
                Part::Module(Box::new(engine_hands::HandsModule)),
                #[cfg(feature = "ui3d")]
                Part::Module(Box::new(engine_ui3d::Ui3dModule)),
                #[cfg(feature = "console")]
                Part::Console,
                #[cfg(feature = "jobs-ts")]
                Part::Module(Box::new(engine_jobs_ts::JobsModule)),
                #[cfg(feature = "save")]
                Part::Module(Box::new(engine_save::SaveModule::default())),
                #[cfg(feature = "line")]
                Part::Module(Box::new(engine_line::LineModule)),
                #[cfg(feature = "nav")]
                Part::Module(Box::new(engine_nav::NavModule)),
                #[cfg(feature = "nav")]
                Part::Module(Box::new(engine_nav::crowd::CrowdModule)),
                #[cfg(feature = "path")]
                Part::Module(Box::new(engine_path::PathModule)),
                #[cfg(feature = "timeline")]
                Part::Module(Box::new(engine_timeline::TimelineModule)),
                #[cfg(feature = "tilemap")]
                Part::Module(Box::new(engine_tilemap::TileMapModule)),
                #[cfg(feature = "tilemap")]
                Part::Module(Box::new(engine_tilemap::GridMapModule)),
                #[cfg(feature = "terrain")]
                Part::Module(Box::new(engine_terrain::TerrainModule)),
                #[cfg(feature = "scatter")]
                Part::Module(Box::new(engine_scatter::ScatterModule)),
                #[cfg(feature = "fluid")]
                Part::Module(Box::new(engine_fluid::FluidModule)),
                #[cfg(feature = "cells")]
                Part::Module(Box::new(engine_cells::CellsModule)),
                #[cfg(feature = "weather")]
                Part::Module(Box::new(engine_weather::WeatherModule)),
                #[cfg(feature = "netplay")]
                Part::Module(Box::new(engine_net::NetModule)),
                #[cfg(feature = "ask")]
                Part::Module(Box::new(engine_ask::AskModule)),
            ],
            ops: crate::builtin_ops(),
            #[cfg(feature = "xr")]
            eye_gaze: None,
            #[cfg(feature = "netplay")]
            sessions: None,
        }
    }

    /// Adds a simulation module (components, resources, systems, snapshot state).
    pub fn module(mut self, module: impl Module) -> Self {
        self.parts.push(Part::Module(Box::new(module)));
        self
    }

    /// Adds one operation (make it with [`crate::op`]).
    /// Replaces the module that has the same [`Module::name`] (for example the standard
    /// `save` module with `SaveModule::with(migrations)`); adds it if there is none.
    pub fn replace(mut self, module: impl Module) -> Self {
        let name = module.name();
        let at = self
            .parts
            .iter()
            .position(|p| matches!(p, Part::Module(m) if m.name() == name));
        match at {
            Some(i) => self.parts[i] = Part::Module(Box::new(module)),
            None => self.parts.push(Part::Module(Box::new(module))),
        }
        self
    }

    /// Adds one operation of the game; its name must be `lower_snake_case` and unique.
    pub fn op(mut self, op: Op) -> Self {
        self.ops.push(op);
        self
    }

    /// Adds several operations.
    pub fn ops(mut self, ops: impl IntoIterator<Item = Op>) -> Self {
        self.ops.extend(ops);
        self
    }

    /// Registers the game's eye gaze function (decision 0990), called once per headset frame
    /// with where the player looks. Only a game that has one asks the headset for eye gaze,
    /// and only while the player has the setting `xr.eye_gaze` on. A second call replaces it.
    #[cfg(feature = "xr")]
    pub fn eye_gaze(mut self, make: engine_xr::gaze::MakeGazeFn) -> Self {
        self.eye_gaze = Some(make);
        self
    }

    /// Registers the game's session function (decision 0817), called after every tick with the
    /// world to read and the [`engine_net::Session`] to ask: a game's menus host, join and
    /// leave through it. The window and the headset run it, and run the ticks the session
    /// hands them. A second call replaces it.
    #[cfg(feature = "netplay")]
    pub fn sessions(mut self, make: engine_net::MakeSessionFn) -> Self {
        self.sessions = Some(make);
        self
    }

    /// Checks names (module names and operation names must be unique; operation names are
    /// `lower_snake_case`, and the part before the first `_` is the group) and builds.
    pub fn build(self) -> Result<Engine, Errors> {
        let problems = self.problems();
        if !problems.is_empty() {
            return Err(Errors(problems));
        }
        Ok(self.finish())
    }

    /// What [`EngineBuilder::build`] refuses: repeated or badly formed names.
    fn problems(&self) -> Vec<Diagnostic> {
        let mut problems = Vec::new();
        let mut seen = BTreeSet::new();
        for part in &self.parts {
            if let Part::Module(m) = part
                && !seen.insert(m.name())
            {
                problems.push(
                    Diagnostic::error(codes::DUPLICATE, format!("two modules are named `{}`", m.name()))
                        .fix("give each module a unique `Module::name` (it keys snapshot data)"),
                );
            }
        }
        let mut names = BTreeSet::new();
        for op in &self.ops {
            let name = op.info.name;
            let well_formed = name.starts_with(|c: char| c.is_ascii_lowercase())
                && name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
            if !well_formed {
                problems.push(
                    Diagnostic::error(
                        codes::BAD_NAME,
                        format!("operation name `{name}` is not lower_snake_case"),
                    )
                    .fix("name it `group_verb`, for example `orbit_set`"),
                );
            }
            if !names.insert(name) {
                problems.push(
                    Diagnostic::error(codes::DUPLICATE, format!("two operations are named `{name}`"))
                        .fix("rename the game's operation; `sproutyard ops --brief` lists the engine's"),
                );
            }
        }
        problems
    }

    /// Builds without checking names; [`EngineBuilder::build`] checks first.
    fn finish(self) -> Engine {
        let parts = self.parts;
        let modules: Modules = Arc::new_cyclic(|_weak: &std::sync::Weak<Vec<Box<dyn Module>>>| {
            parts
                .into_iter()
                .map(|part| match part {
                    Part::Module(m) => m,
                    #[cfg(feature = "console")]
                    Part::Console => {
                        // A weak handle, for the same reason as the script module's.
                        let weak = std::sync::Weak::clone(_weak);
                        Box::new(engine_console::ConsoleModule::new(move || {
                            weak.upgrade().map(|m| registry_with(&m)).unwrap_or_default()
                        })) as Box<dyn Module>
                    }
                    #[cfg(feature = "script")]
                    Part::Script => {
                        // A weak handle: the module list owns the script module, so a strong
                        // one would be a reference cycle that never frees.
                        let weak = std::sync::Weak::clone(_weak);
                        Box::new(engine_script::ScriptModule::new(move || {
                            // The engine outlives its simulations, so the list is there; an
                            // empty registry is the harmless answer if it ever is not.
                            weak.upgrade().map(|m| registry_with(&m)).unwrap_or_default()
                        })) as Box<dyn Module>
                    }
                })
                .collect::<Vec<_>>()
        });
        let registry = registry_with(&modules);
        Engine(Arc::new(Inner {
            modules,
            registry,
            ops: Arc::new(self.ops),
            #[cfg(feature = "xr")]
            eye_gaze: self.eye_gaze,
            #[cfg(feature = "netplay")]
            sessions: self.sessions,
        }))
    }
}

impl Engine {
    /// The built-in engine (everything compiled into this build, nothing a game added).
    pub fn standard() -> Engine {
        static STANDARD: OnceLock<Engine> = OnceLock::new();
        STANDARD
            // The built-in names are unique; the test `built_in_names_are_unique` checks them.
            .get_or_init(|| EngineBuilder::standard().finish())
            .clone()
    }

    /// Starts from the built-in engine; add a game's modules and operations, then `build`.
    pub fn builder() -> EngineBuilder {
        EngineBuilder::standard()
    }

    /// The modules every simulation of this engine runs with, in a fixed order.
    pub fn modules(&self) -> Modules {
        Arc::clone(&self.0.modules)
    }

    /// Every component and resource type a scene may contain.
    pub fn registry(&self) -> &Registry {
        &self.0.registry
    }

    /// The game's eye gaze function, if it registered one ([`EngineBuilder::eye_gaze`]).
    #[cfg(feature = "xr")]
    pub fn eye_gaze(&self) -> Option<engine_xr::gaze::MakeGazeFn> {
        self.0.eye_gaze
    }

    /// The game's session function, if it registered one ([`EngineBuilder::sessions`]).
    #[cfg(feature = "netplay")]
    pub fn sessions(&self) -> Option<engine_net::MakeSessionFn> {
        self.0.sessions
    }

    pub(crate) fn ops(&self) -> Arc<Vec<Op>> {
        Arc::clone(&self.0.ops)
    }

    /// Loads scene text. Relative asset paths resolve against `dir`.
    pub fn load_text(&self, text: &str, shown: Option<&str>, seed: u64, dir: &Path) -> Result<Sim, Errors> {
        let mut sim = Sim::with_modules(text, shown, seed, self.modules(), dir.to_path_buf())?;
        // Observing hosts keep debug layers and script shapes (decision 0631); a packaged
        // game builds its worlds elsewhere and has neither.
        engine_core::debug::install(&mut sim.world);
        sim.world.init_resource::<engine_core::debug::DebugShapes>();
        Ok(sim)
    }

    /// Loads a scene file. Relative asset paths resolve against its directory.
    pub fn load_file(&self, path: &Path, shown: &str, seed: u64) -> Result<Sim, Errors> {
        let text = crate::read_game_text(path, shown)?;
        self.load_text(&text, Some(shown), seed, path.parent().unwrap_or(Path::new("")))
    }
}

/// The built-in engine's modules ([`Engine::standard`]).
pub fn modules() -> Modules {
    Engine::standard().modules()
}

/// The built-in engine's registry ([`Engine::standard`]).
pub fn registry() -> Registry {
    registry_with(&modules())
}

/// Queues an input file (script or recording) and extra events into a fresh simulation.
pub(crate) fn feed(
    agent: &Agent,
    sim: &mut Sim,
    file: Option<&str>,
    events: &[InputEvent],
) -> Result<(), Errors> {
    let mut all = Vec::new();
    if let Some(f) = file {
        all.extend(engine_input::load_events(&agent.resolve(f)?, f)?);
    }
    all.extend_from_slice(events);
    if !all.is_empty() {
        engine_input::feed(&mut sim.world, &all)?;
    }
    Ok(())
}

/// Writes the simulation's input recording; returns the number of events.
pub(crate) fn write_recording(agent: &Agent, sim: &Sim, out: &str) -> Result<usize, Errors> {
    let file = engine_input::recording(&sim.world);
    write_atomic(&agent.resolve(out)?, out, file.to_text().as_bytes())?;
    Ok(file.events.len())
}

/// Plays `sound` events through the default audio device (windowed mode only).
#[cfg(feature = "audio")]
pub use engine_audio::Player as SoundPlayer;
/// The synth host and the synth crate (decision 0220).
#[cfg(feature = "audio")]
pub use engine_audio::{SoundDirection, SynthHost, synth};

/// A build without the `audio` feature has no sound device: [`SoundPlayer::new`] says so,
/// as it would on a machine with no audio output, and windowed play runs silent.
#[cfg(not(feature = "audio"))]
pub struct SoundPlayer(std::convert::Infallible);

// The other methods of this stub never run (the type cannot be made); they mirror the real ones.
#[cfg(not(feature = "audio"))]
#[allow(missing_docs)]
impl SoundPlayer {
    /// Always an error: this build leaves audio out.
    pub fn new(_base_dir: std::path::PathBuf) -> Result<Self, String> {
        Err("this build leaves out audio (cargo feature `audio`)".into())
    }
    /// Always an error, like [`SoundPlayer::new`].
    pub fn with_buffer(_base_dir: std::path::PathBuf, _buffer: Option<u32>) -> Result<Self, String> {
        Err("this build leaves out audio (cargo feature `audio`)".into())
    }
    pub fn set_head(&mut self, _head: Option<([f32; 3], [f32; 4])>) {
        match self.0 {}
    }
    pub fn play_new(&mut self, _log: &engine_core::EventLog) -> Vec<String> {
        match self.0 {}
    }
    pub fn update(&mut self, _world: &mut bevy_ecs::world::World, _dt: f32) -> Vec<String> {
        match self.0 {}
    }
    pub fn frame(&mut self, _world: &mut bevy_ecs::world::World, _dt: f32) -> Vec<String> {
        match self.0 {}
    }
    pub fn set_bus_volume(&mut self, _bus: &str, _volume: f32) {
        match self.0 {}
    }
}

/// Loads a scene file with the built-in engine ([`Engine::load_file`] for a game's engine).
pub fn load_file(path: &Path, shown: &str, seed: u64) -> Result<Sim, Errors> {
    Engine::standard().load_file(path, shown, seed)
}

/// Queues one live input change for `tick`: a device input (`key:KeyW`) or, with
/// `direct`, an action set directly (a UI button).
pub fn queue_live(sim: &mut Sim, tick: u64, name: &str, direct: bool, value: f32) -> Result<(), Errors> {
    let event = InputEvent {
        tick,
        input: (!direct).then(|| name.to_string()),
        action: direct.then(|| name.to_string()),
        value,
        ..InputEvent::default()
    };
    engine_input::feed(&mut sim.world, &[event])
}

/// Queues the events of an input file (script or recording) into a fresh simulation.
pub fn feed_file(sim: &mut Sim, path: &std::path::Path, shown: &str) -> Result<(), Errors> {
    let events = engine_input::load_events(path, shown)?;
    engine_input::feed(&mut sim.world, &events)
}

/// Writes the simulation's input recording to `path` (atomically); returns the event count.
pub fn save_recording(sim: &Sim, path: &std::path::Path, shown: &str) -> Result<usize, Errors> {
    let file = engine_input::recording(&sim.world);
    write_atomic(path, shown, file.to_text().as_bytes())?;
    Ok(file.events.len())
}

#[cfg(test)]
mod tests {
    use super::EngineBuilder;

    #[test]
    fn built_in_names_are_unique() {
        let problems = EngineBuilder::standard().problems();
        assert!(problems.is_empty(), "{problems:?}");
    }

    /// TLS-6 (decision 0638): the console module is in the build exactly when the feature is,
    /// so a package built without it has none.
    #[test]
    fn the_console_module_follows_its_feature() {
        let has = super::modules().iter().any(|m| m.name() == "console");
        assert_eq!(has, cfg!(feature = "console"));
    }
}
