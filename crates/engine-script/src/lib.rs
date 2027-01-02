//! Sproutyard game scripts (plan line 4, decision 0022).
//!
//! Game logic is TypeScript. An entity with a [`Script`] component names a `.ts` file
//! (relative to the scene). The file is an ES module that exports
//! `update(self: Entity): void`; it runs once per tick for every entity that uses it, in
//! [`Stage::Script`], in entity-id order. Types are removed with oxc (no type checking at
//! run time) and the JavaScript runs in QuickJS-ng, an interpreter with no JIT.
//!
//! Determinism: the clock (`Date`, `performance`), `Math.random`, `WeakRef` and
//! `FinalizationRegistry` are removed; `Math.sin`, `Math.pow` and every other
//! transcendental function are replaced by the pure-Rust `libm` versions so results do not
//! depend on the platform's C library; `**` is rewritten to `Math.pow`. Randomness comes from
//! `engine.rand()` (the simulation's seeded RNG). Object and `Map` iteration order is fixed by
//! the language (insertion order).
//!
//! State: the script host is rebuilt from the files whenever the world is (re)loaded or
//! restored, so module-level variables do not survive snapshots. Keep per-entity state in
//! `self.state` (saved as the [`ScriptState`] component, part of the state hash) or in
//! components.
//!
//! Imports: a script may import another `.ts` file of the project with a relative path
//! (`import { f } from "./lib/f"`); see [`imports`] (decision 0361). Each file is one module
//! per world, and errors name the TypeScript file and line.
//!
//! Errors are data: a script that fails to load fails the scene load with a `script.*`
//! diagnostic (file, line, column); an exception during a tick becomes a `script_error`
//! event and the tick goes on.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

pub mod check;
pub mod convert;
mod cost;
mod game;
mod hand_mail;
mod imports;
pub mod listen;
pub mod strip;
mod switch;
pub mod typings;

pub use cost::FileCost;

use bevy_ecs::prelude::*;
use bevy_reflect::{FromReflect, Reflect};
use engine_core::actions::ActionState;
use engine_core::active::Inactive;
use engine_core::builtin::{DEFAULT_DT, FixedStep, SimClock};
use engine_core::cells::{CellAccess, CellState};
use engine_core::hierarchy::ChildOf;
use engine_core::jobdata::{JobArgMode, JobCall, JobCallArg, JobData, JobRunner, JobValues};
use engine_core::module::{
    CrowdAccess, CrowdFilter, CrowdTarget, DestroyHooks, EventLog, FluidAccess, Module, NavAccess,
    OverlapQuery, PathAccess, Pose, QueryFilter, QueryShape, RayAllQuery, RayCaster, RayFilter,
    ScatterAccess, ScatterFilter, ScatterPlant, ScatterRowView, SceneDir, ShapeCastQuery, Stage, TileAccess,
};
use engine_core::noise;
use engine_core::pointer;
use engine_core::rng::SimRng;
use engine_core::scene::{SceneId, SceneName};
use engine_core::tags::Tags;
use engine_core::tween;
use engine_core::weather::{
    WarmthAccess, WarmthPlace, WeatherAccess, WeatherArea, WeatherQuantity, WeatherRect,
};
use engine_core::{Diagnostic, Errors, Kind, Registry, Severity};
use rquickjs::function::Opt;
/// A script string argument read in place (no Rust copy): `.as_str()` borrows it.
type JsStr<'js> = rquickjs::CString<'js, rquickjs::Utf8>;
use rquickjs::{
    Context, Ctx, Exception, Function, Module as JsModule, Object, Runtime, TypedArray, Value, qjs,
};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError};

/// Stable error codes of this crate.
pub mod codes {
    /// A script file cannot be read.
    pub const READ: &str = "script.read";
    /// A script has a syntax error (types are removed before running).
    pub const SYNTAX: &str = "script.syntax";
    /// A script throws while loading, or its module cannot be evaluated.
    pub const LOAD: &str = "script.load";
    /// A script does not export an `update` function.
    pub const NO_UPDATE: &str = "script.no_update";
    /// The script module's snapshot bytes (heard events, decision 0367) cannot be read.
    pub const SNAPSHOT: &str = "script.snapshot";
    /// The JavaScript engine could not be created.
    pub const ENGINE: &str = "script.engine";
    /// One script call ran longer than [`STEP_BUDGET`](super::STEP_BUDGET) allows (an
    /// endless loop, usually). The call is stopped; the tick goes on.
    pub const BUDGET: &str = "script.budget";
    /// An imported file does not exist or cannot be read. The diagnostic names the importing
    /// file and line.
    pub const IMPORT_MISSING: &str = "script.import_missing";
    /// An import leaves the project folder (the folder with `marionette.json`, or the
    /// scene's folder when there is none).
    pub const IMPORT_OUTSIDE: &str = "script.import_outside";
    /// An import names a package or an absolute path; only `./` and `../` paths work.
    pub const IMPORT_BARE: &str = "script.import_bare";
    /// A script calls `import()`; only static imports work.
    pub const IMPORT_DYNAMIC: &str = "script.import_dynamic";
    /// Warning: a top-level `let` or `var` is module state, which a save does not keep.
    pub const MODULE_STATE: &str = "script.module_state";
    /// `script_check`: a string meant as a component name (`get`, `set`, `has`, `patch`,
    /// `engine.query`) is not a component. The runtime throws the same code.
    pub const UNKNOWN_COMPONENT: &str = "script.unknown_component";
    /// `script_check`: a string meant as a resource name is not a resource.
    pub const UNKNOWN_RESOURCE: &str = "script.unknown_resource";
    /// `script_check`: `engine.<name>` is not a member of `engine`.
    pub const UNKNOWN_ENGINE_MEMBER: &str = "script.unknown_engine_member";
    /// A script asks for one more entity in a world that holds [`super::MAX_ENTITIES`].
    pub const TOO_MANY_ENTITIES: &str = "script.too_many_entities";
    /// `script_check`: `tsc` reported a type error (only with `types: true`).
    pub const TYPE: &str = "script.type";
}

/// Most memory the script heap of one world may use. Past it, allocations throw inside the
/// script (a `script_error` event), and the engine goes on (decision 0032).
pub const MEMORY_LIMIT: usize = 64 << 20;

/// Most work one script call (module load, or one entity's hooks in a tick) may do, in
/// QuickJS interrupt checks. The interpreter checks every fixed number of operations (about
/// 10,000 jumps and calls), so the cut-off point is deterministic for a given history. About a
/// second of pure looping on a desktop CPU. Work the interpreter does not see is charged
/// against the same budget (decision 0773, [`Cost`]).
pub const STEP_BUDGET: u64 = 50_000;

/// Most scene entities a world may hold for a script to add another. [`STEP_BUDGET`] bounds one
/// call; this bounds a spawn loop that runs again every tick. Ten times what a scene of
/// entities is meant for: thousands of like things are crowd or scatter rows.
pub const MAX_ENTITIES: usize = 500_000;

/// What the parts of a script call cost, in shares of one interrupt check. An engine call is
/// one operation to the interpreter however much it does in Rust, and memory it takes there is
/// not the script heap's: uncounted, `while (true) engine.spawn(...)` ate the machine's memory
/// long before [`STEP_BUDGET`] stopped it.
struct Cost;

impl Cost {
    /// One interrupt check.
    const CHECK: u64 = 64;
    /// Any engine call: 3.2 million a call.
    const CALL: u64 = 1;
    /// A promise job: 12,500 a call. Not for its time: jobs that each leave two fill the script
    /// heap, and QuickJS ends the process when it cannot allocate while settling a promise.
    const JOB: u64 = 256;
    /// An entity made: 200,000 a call.
    const ENTITY: u64 = 16;
    /// Entities looked at per unit, for calls that go through all of them.
    const SCANNED: u64 = 64;
    /// Bytes of text kept outside the script heap (events, component values) per unit: 51 MB a
    /// call.
    const TEXT: u64 = 16;
    /// A question that goes through bodies or rows: 200,000 a call.
    const QUERY: u64 = 16;
    /// A route search: 12,500 a call.
    const ROUTE: u64 = 256;
    /// All a call may spend.
    const ALL: u64 = STEP_BUDGET * Self::CHECK;
}

/// Most native stack one script call may use; deeper recursion throws a `RangeError`.
pub const STACK_LIMIT: usize = 512 << 10;

/// Runs a TypeScript file every tick. `path` is relative to the scene file. The module must
/// export `function update(self: Entity): void` (see the generated `sproutyard.d.ts`).
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct Script {
    pub path: String,
}

/// A script's per-entity state (`self.state`), as JSON text. Written by the engine after
/// each `update`; part of the state hash and of snapshots.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct ScriptState {
    pub data: String,
}

/// Starting state given when a script spawned the entity (`engine.spawn(.., .., state)`), as
/// JSON text. The entity's first turn reads it as `self.state` for `start`, then removes it.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct ScriptInit {
    pub data: String,
}

/// Pending timers of one entity (`engine.after`, `engine.every`), as JSON text. Written by
/// the engine; present only on entities that ever scheduled a timer. Part of the state hash
/// and of snapshots, so timers survive save and restore.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct ScriptTimers {
    pub data: String,
}

/// Messages waiting for an entity's script (`engine.send`), as JSON text: a list of
/// `{from, kind, detail}`. Written by the engine; delivered to `onMessage` at the start of the
/// entity's next turn (the same tick if it has not run yet). Part of the state hash and of
/// snapshots.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
pub struct ScriptInbox {
    pub data: String,
}

/// Marks an entity for removal: at the end of the script stage of tick `tick` (or the first
/// later one), the entity's script gets `onDestroy`, then the entity is removed.
/// `engine.destroy` adds it; scene files may use it for a fixed lifetime.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
pub struct DestroyAt {
    pub tick: u64,
}

/// The next scene id for spawned entities: now a core resource shared with prefab spawning
/// (decision 0346), kept under this path for code that names it here.
pub use engine_core::copy::SpawnIds;

/// Most `onDestroy` rounds per tick (an `onDestroy` may destroy more entities). Entities
/// still marked after this many rounds are handled in the next tick.
pub const MAX_DESTROY_ROUNDS: usize = 64;

/// The script module. `registry` builds the engine-wide type registry (scripts read and
/// write any registered component by name).
pub struct ScriptModule {
    registry: Box<dyn Fn() -> Registry + Send + Sync>,
    cache: OnceLock<Arc<Registry>>,
}

impl ScriptModule {
    pub fn new(registry: impl Fn() -> Registry + Send + Sync + 'static) -> Self {
        Self {
            registry: Box::new(registry),
            cache: OnceLock::new(),
        }
    }
    fn registry(&self) -> Arc<Registry> {
        Arc::clone(self.cache.get_or_init(|| Arc::new((self.registry)())))
    }
}

impl Module for ScriptModule {
    fn name(&self) -> &'static str {
        "script"
    }
    fn register(&self, r: &mut Registry) {
        r.register_component::<Script>();
        r.register_component::<ScriptState>();
        r.register_component::<ScriptInit>();
        r.register_component::<ScriptTimers>();
        r.register_component::<ScriptInbox>();
        r.register_component::<DestroyAt>();
        // Event kinds a script listens to (decision 0367).
        r.register_component::<listen::EventListen>();
        r.set_check("EventListen", listen::check);
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(run_scripts.in_set(engine_core::sets::ScriptSet::Scripts));
        schedule.add_systems(
            switch::after_scripts
                .after(engine_core::active::OffUpdate::AfterScripts)
                .before(Stage::Logic),
        );
    }
    /// The previous tick's events that listeners hear next (decision 0367): a snapshot
    /// restored into a fresh simulation has no log to read them from.
    fn save(&self, world: &World) -> Option<Vec<u8>> {
        let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
        listen::save(world, previous_tick(world, tick))
    }
    fn load(&self, world: &mut World, bytes: &[u8]) -> engine_core::Result<()> {
        listen::load(world, bytes)
    }
    /// Script files are read, and a bad import refused, when the world is built (decision
    /// 0351).
    fn reload_on_edit(&self) -> &'static [&'static str] {
        &["Script"]
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        let host = ScriptHost::build(world, self.registry())?;
        match host {
            Some(h) => world.insert_resource(h),
            None => {
                world.remove_resource::<ScriptHost>();
            }
        }
        Ok(())
    }
}

/// What a hot reload did.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Reloaded {
    /// Script paths now loaded (`Script.path` values).
    pub scripts: Vec<String>,
    /// Module files whose code changed, appeared or went away (module names: paths from the
    /// scene's folder).
    pub changed: Vec<String>,
    /// Scripts that reach a changed file, themselves included, through their imports.
    pub reached: Vec<String>,
    /// `script.module_state` warnings of the new code.
    pub warnings: Vec<Diagnostic>,
}

/// Re-reads every script file of `world`, and every file they import, and replaces the
/// running scripts (hot reload). Components, `ScriptState`, the tick and the RNG are
/// untouched. On error the old scripts keep running.
pub fn reload(world: &mut World) -> engine_core::Result<Reloaded> {
    let Some((registry, before)) = world.get_resource::<ScriptHost>().map(|h| {
        let store = imports::lock(&h.store);
        // Copied because the old host (and its store) is replaced by the new one below.
        let code: BTreeMap<String, String> = store
            .units
            .iter()
            .map(|(n, u)| (n.clone(), u.js.clone()))
            .collect();
        (Arc::clone(&h.registry), code)
    }) else {
        // No scripts were loaded before; nothing in this world can have changed meaning.
        return Ok(Reloaded::default());
    };
    match ScriptHost::build(world, registry)? {
        Some(h) => {
            let mut out = Reloaded {
                scripts: h.scripts.iter().cloned().collect(),
                warnings: h.warnings.clone(),
                ..Reloaded::default()
            };
            {
                let store = imports::lock(&h.store);
                let now: BTreeSet<&String> = store.units.keys().collect();
                let mut changed: BTreeSet<String> = before
                    .iter()
                    .filter(|(n, js)| store.units.get(*n).is_none_or(|u| &u.js != *js))
                    .map(|(n, _)| n.clone())
                    .collect();
                changed.extend(now.into_iter().filter(|n| !before.contains_key(*n)).cloned());
                out.reached = h
                    .scripts
                    .iter()
                    .filter(|p| {
                        let name = h.project.entry_name(p);
                        store.reach(&name).iter().any(|m| changed.contains(m))
                    })
                    .cloned()
                    .collect();
                out.changed = changed.into_iter().collect();
            }
            world.insert_resource(h);
            Ok(out)
        }
        None => {
            world.remove_resource::<ScriptHost>();
            Ok(Reloaded::default())
        }
    }
}

/// The `script.module_state` warnings of the scripts loaded in `world` (also logged as
/// `script_warning` events when the scripts load).
pub fn warnings(world: &World) -> Vec<Diagnostic> {
    world
        .get_resource::<ScriptHost>()
        .map(|h| h.warnings.clone())
        .unwrap_or_default()
}

/// What a script call may touch, set only while `run_scripts` calls into JavaScript. The
/// world is moved in for the calls and moved back out after them, so engine functions called
/// from JavaScript reach it through this lock and nothing else can touch it meanwhile (no
/// pointer, nothing for the compiler to take on trust).
struct Lent {
    world: World,
    bridge: Bridge,
}

/// Lookups for the current script calls.
struct Bridge {
    /// The running call's work so far, shared with the interrupt handler ([`Cost`]).
    fuel: Arc<AtomicU64>,
    registry: Arc<Registry>,
    ids: BTreeMap<u64, Entity>,
    /// Scene names to ids; the lowest id wins when a name repeats.
    names: BTreeMap<String, u64>,
    current: u64,
    /// When the slice of a script slow system being called started (decision 0355): wall
    /// time for `observe_stats`, never read by the simulation.
    slow_started: Option<engine_host::time::Instant>,
}

impl Bridge {
    /// Charges `units` of [`Cost`] to the running call.
    fn charge(&self, units: u64) {
        self.fuel.fetch_add(units, Ordering::Relaxed);
    }

    /// Charges a walk over every entity.
    fn charge_scan(&self) {
        self.charge(self.ids.len() as u64 / Cost::SCANNED);
    }

    /// Refuses one more entity in a full world.
    fn room(&self, ctx: &Ctx<'_>) -> rquickjs::Result<()> {
        if self.ids.len() < MAX_ENTITIES {
            return Ok(());
        }
        Err(throw(
            ctx,
            format!(
                "{}: the world holds {MAX_ENTITIES} entities, the most a script may fill it to; destroy some, or use crowd or scatter rows",
                codes::TOO_MANY_ENTITIES
            ),
        ))
    }

    /// Runs `put`, which takes `id` out of the world at once with everything under it
    /// (`crowdPut`, `scatterPut`), and drops them all here, so later calls this tick find them
    /// gone instead of reaching for them.
    fn put_back<R>(
        &mut self,
        world: &mut World,
        id: u64,
        put: impl FnOnce(&mut World) -> Result<R, String>,
    ) -> Result<R, String> {
        self.charge_scan();
        let mut gone = engine_core::hierarchy::descendants(world, &[id]);
        gone.push(id);
        // Names are copied before the entities that hold them go.
        let named: Vec<Option<String>> = gone
            .iter()
            .map(|id| Some(world.get::<SceneName>(*self.ids.get(id)?)?.0.clone()))
            .collect();
        let out = put(world)?;
        for id in &gone {
            self.ids.remove(id);
        }
        for (id, name) in gone.iter().zip(named) {
            let Some(name) = name.filter(|n| self.names.get(n) == Some(id)) else {
                continue;
            };
            // The next entity of that name, if any, is now the one the name finds.
            self.charge_scan();
            let next = self
                .ids
                .iter()
                .find(|(_, e)| world.get::<SceneName>(**e).is_some_and(|n| n.0 == name))
                .map(|(id, _)| *id);
            match next {
                Some(next) => self.names.insert(name, next),
                None => self.names.remove(&name),
            };
        }
        Ok(out)
    }

    /// Runs `take`, which makes entities out of a row, and charges those it made.
    fn take_out(
        &self,
        ctx: &Ctx<'_>,
        world: &mut World,
        take: impl FnOnce(&mut World) -> Result<u64, String>,
    ) -> rquickjs::Result<f64> {
        self.room(ctx)?;
        // Ids are handed out in order, so the counter tells how many were made. A world where
        // none was made yet has no counter and pays for the root alone.
        let next = |w: &World| w.get_resource::<SpawnIds>().map(|s| s.next);
        let before = next(world);
        let id = take(world).map_err(|m| throw(ctx, format!("script.bad_value: {m}")))?;
        let made = next(world)
            .zip(before)
            .map_or(1, |(after, before)| after.saturating_sub(before));
        self.charge(Cost::ENTITY * made.max(1));
        Ok(id as f64)
    }
}

type Shared = Arc<Mutex<Option<Lent>>>;

/// Global JavaScript object holding each loaded script's module namespace by path. Keeping
/// them in JavaScript (not as saved handles in Rust) leaves this host plain data that is safe
/// to send between threads, which rquickjs' saved handles are not.
const MODULES: &str = "__sproutyardModules";

/// Loaded scripts of one world. Field order matters: the context is dropped before the
/// runtime.
#[derive(Resource)]
pub struct ScriptHost {
    /// Paths whose modules are in the `MODULES` object.
    scripts: std::collections::BTreeSet<String>,
    /// Scripts first used by a spawned entity that failed to load (reported once).
    failed: std::collections::BTreeSet<String>,
    bridge: Shared,
    /// An empty world that stands in for the real one while scripts hold it (see `lend`).
    /// Kept between ticks: making a fresh empty world costs about 80 allocations.
    spare: Mutex<Option<World>>,
    registry: Arc<Registry>,
    /// Interrupt checks used by the current call; reset before each call.
    fuel: Arc<AtomicU64>,
    /// Every prepared module (entry scripts and what they import), shared with the module
    /// loader on `rt`.
    store: imports::SharedStore,
    project: imports::Project,
    /// `script.module_state` warnings from loading.
    warnings: Vec<Diagnostic>,
    /// What the stage keeps between ticks: the id and name maps, queries, costs, repeats.
    stage: cost::Stage,
    ctx: Context,
    rt: Runtime,
}

fn engine_error(e: impl std::fmt::Display) -> Errors {
    Diagnostic::error(codes::ENGINE, format!("cannot create the script engine: {e}")).into()
}

/// The pending exception as text (message and stack).
fn exception_text(ctx: &Ctx<'_>, e: rquickjs::Error) -> String {
    if !matches!(e, rquickjs::Error::Exception) {
        return e.to_string();
    }
    let v: Value = ctx.catch();
    if let Some(ex) = v.as_exception() {
        let msg = ex.message().unwrap_or_default();
        let stack = ex.stack().unwrap_or_default();
        return if stack.is_empty() {
            msg
        } else {
            format!("{msg}\n{}", stack.trim_end())
        };
    }
    ctx.json_stringify(v)
        .ok()
        .flatten()
        .and_then(|s| s.to_string().ok())
        .unwrap_or_else(|| "unknown exception".into())
}

/// Loads one entry script (and everything it imports, through the module loader) and
/// returns its namespace. Helpers' top levels run inside the same work budget.
fn import_entry<'js>(
    ctx: &Ctx<'js>,
    fuel: &AtomicU64,
    store: &imports::SharedStore,
    path: &str,
    name: &str,
) -> engine_core::Result<Object<'js>> {
    let load_err = |msg: String| -> Errors {
        let msg = imports::lock(store).remap(&msg);
        Diagnostic::error(codes::LOAD, msg).file(path.to_string()).into()
    };
    fuel.store(0, Ordering::Relaxed);
    let ns = guarded(ctx, fuel, || {
        let promise = JsModule::import(ctx, name)?;
        // As `Promise::finish`, with each job charged: a top-level `await` loop never reaches
        // an interrupt check by itself.
        loop {
            if let Some(ns) = promise.result::<Object>() {
                return ns;
            }
            if fuel.load(Ordering::Relaxed) >= Cost::ALL {
                return Err(throw(ctx, "a top-level `await` did not end".into()));
            }
            if !run_one_job(ctx) {
                return Err(rquickjs::Error::WouldBlock);
            }
            fuel.fetch_add(Cost::JOB, Ordering::Relaxed);
        }
    })
    .map_err(load_err)?;
    // Work the top level started and did not wait for belongs to this file, not to the first
    // entity that has a turn.
    if let Some(text) = drain_jobs(ctx, fuel, &Cell::new(false)) {
        return Err(load_err(text));
    }
    let update: Option<Function> = ns.get("update").ok();
    if update.is_none() {
        return Err(
            Diagnostic::error(codes::NO_UPDATE, "the script does not export `update`")
                .file(path.to_string())
                .fix("add `export function update(self: Entity): void { ... }`")
                .into(),
        );
    }
    Ok(ns)
}

/// A fresh JavaScript engine with every script of `entries` (path and module name) loaded from
/// `store`.
fn start(
    fuel: &Arc<AtomicU64>,
    store: &imports::SharedStore,
    bridge: &Shared,
    entries: &[(String, String)],
) -> engine_core::Result<(Context, Runtime)> {
    // Set-up is no script's work, and the last call may have spent its budget.
    fuel.store(0, Ordering::Relaxed);
    let rt = Runtime::new().map_err(engine_error)?;
    // Runaway scripts fail as data instead of taking the engine down (decision 0032):
    // bounded heap, bounded stack, bounded work per call.
    rt.set_memory_limit(MEMORY_LIMIT);
    rt.set_max_stack_size(STACK_LIMIT);
    rt.set_loader(
        imports::StoreResolver(Arc::clone(store)),
        imports::StoreLoader(Arc::clone(store)),
    );
    let f = Arc::clone(fuel);
    rt.set_interrupt_handler(Some(Box::new(move || {
        f.fetch_add(Cost::CHECK, Ordering::Relaxed) >= Cost::ALL
    })));
    // A rejection nobody handles reaches the prelude, which reports it with the call whose
    // jobs ran ([`drain_jobs`]); without this, rquickjs drops it.
    rt.set_host_promise_rejection_tracker(Some(Box::new(|ctx, _promise, reason, handled| {
        let Ok(note) = ctx.globals().get::<_, Function>("__rejected") else {
            return;
        };
        if note.call::<_, ()>((reason, handled)).is_err() {
            ctx.catch();
        }
    })));
    let ctx = Context::full(&rt).map_err(engine_error)?;
    ctx.with(|ctx| install(&ctx, bridge)).map_err(engine_error)?;
    ctx.with(|ctx| -> engine_core::Result<()> {
        run_prelude(&ctx)?;
        // The prelude's entry points must exist before any script runs.
        let _: Function = ctx.globals().get("__run").map_err(engine_error)?;
        let _: Function = ctx.globals().get("__destroy").map_err(engine_error)?;
        let modules = Object::new(ctx.clone()).map_err(engine_error)?;
        ctx.globals()
            .set(MODULES, modules.clone())
            .map_err(engine_error)?;
        for (path, name) in entries {
            let ns = import_entry(&ctx, fuel, store, path, name)?;
            modules.set(path.as_str(), ns).map_err(engine_error)?;
        }
        Ok(())
    })?;
    Ok((ctx, rt))
}

/// Logs load warnings as `script_warning` events, so a session shows them.
fn log_warnings(world: &mut World, warnings: &[Diagnostic]) {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
        for w in warnings.iter().filter(|w| w.severity == Severity::Warning) {
            log.push(
                tick,
                "script_warning",
                None,
                None,
                serde_json::json!({ "code": w.code, "file": w.file, "line": w.line, "message": w.message }),
            );
        }
    }
}

fn scene_dir(world: &World) -> std::path::PathBuf {
    world
        .get_resource::<SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default()
}

impl ScriptHost {
    /// Builds a host for every distinct `Script.path` in `world`; `None` if there are none.
    fn build(world: &mut World, registry: Arc<Registry>) -> engine_core::Result<Option<Self>> {
        let mut q = world.query::<&Script>();
        let paths: BTreeSet<String> = q.iter(world).map(|s| s.path.clone()).collect();
        if paths.is_empty() {
            return Ok(None);
        }
        let dir = scene_dir(world);
        let project = imports::Project::find(&dir);
        let entries: Vec<(String, String)> =
            paths.iter().map(|p| (p.clone(), project.entry_name(p))).collect();
        // Every file is read, stripped and resolved before any JavaScript runs, so a bad
        // import fails here with its own code.
        let mut prepared = imports::Store::default();
        let loaded = imports::load(&project, &dir, &entries, &mut prepared)?;
        let store: imports::SharedStore = Arc::new(Mutex::new(prepared));

        let fuel = Arc::new(AtomicU64::new(0));
        let bridge: Shared = Arc::new(Mutex::new(None));
        let (ctx, rt) = start(&fuel, &store, &bridge, &entries)?;
        let scripts: BTreeSet<String> = entries.into_iter().map(|(path, _)| path).collect();
        log_warnings(world, &loaded.warnings);
        // The paths are copied: the cost table is keyed apart from the loaded set.
        let stage = cost::Stage {
            costs: scripts
                .iter()
                .map(|p| (p.clone(), cost::FileCost::default()))
                .collect(),
            ..Default::default()
        };
        Ok(Some(Self {
            scripts,
            failed: Default::default(),
            bridge,
            spare: Mutex::new(None),
            registry,
            fuel,
            store,
            project,
            warnings: loaded.warnings,
            stage,
            ctx,
            rt,
        }))
    }

    /// Starts the JavaScript engine again when stopped work is still queued in it. QuickJS cannot
    /// drop its jobs, and an interrupt ends only the one that runs. The modules come from the
    /// store, not from disk. They lose their module state, as after a load (`MODULE_STATE`).
    fn restart_if_stuck(&mut self, world: &mut World, tick: u64) {
        if !self.rt.is_job_pending() {
            return;
        }
        let entries: Vec<(String, String)> = self
            .scripts
            .iter()
            .map(|p| (p.clone(), self.project.entry_name(p)))
            .collect();
        match start(&self.fuel, &self.store, &self.bridge, &entries) {
            // The old context goes before its runtime.
            Ok((ctx, rt)) => {
                self.ctx = ctx;
                self.rt = rt;
            }
            Err(e) => {
                // They loaded before, so this is a machine out of memory: no script runs on.
                self.failed.append(&mut self.scripts);
                let message = format!("the scripts could not be started again: {e}");
                let detail = serde_json::json!({ "message": message, "count": 1 });
                world
                    .resource_mut::<EventLog>()
                    .push(tick, "script_error", None, None, detail);
            }
        }
    }

    /// Loads scripts that entities spawned this tick use for the first time. A script that
    /// fails is reported once as a `script_error` event; its entities do nothing until the
    /// next reload.
    fn load_new(&mut self, world: &mut World, tick: u64) {
        let q = self.stage.scripts.get(world);
        let missing: BTreeSet<String> = q
            .iter(world)
            .filter(|s| !self.scripts.contains(&s.path) && !self.failed.contains(&s.path))
            .map(|s| s.path.clone())
            .collect();
        if missing.is_empty() {
            return;
        }
        let dir = scene_dir(world);
        for path in missing {
            let name = self.project.entry_name(&path);
            let entry = [(path.clone(), name.clone())];
            let prepared = imports::load(&self.project, &dir, &entry, &mut imports::lock(&self.store));
            let loaded = prepared.and_then(|loaded| {
                self.ctx.with(|ctx| {
                    let ns = import_entry(&ctx, &self.fuel, &self.store, &path, &name)?;
                    let modules: Object = ctx.globals().get(MODULES).map_err(engine_error)?;
                    modules.set(path.as_str(), ns).map_err(engine_error)
                })?;
                Ok(loaded)
            });
            self.restart_if_stuck(world, tick);
            match loaded {
                Ok(loaded) => {
                    log_warnings(world, &loaded.warnings);
                    self.warnings.extend(loaded.warnings);
                    self.stage.costs.insert(path.clone(), cost::FileCost::default());
                    self.scripts.insert(path);
                }
                Err(errs) => {
                    let first = errs.0.first();
                    let message = first.map(|d| format!("{}: {}", d.code, d.message));
                    let mut detail = serde_json::json!({ "script": path, "message": message.unwrap_or_default(), "count": 1 });
                    // A load error names its file and line itself (decision 0361).
                    if let Some(d) = first {
                        detail["file"] = d.file.clone().unwrap_or_else(|| path.clone()).into();
                        if let Some(line) = d.line {
                            detail["line"] = line.into();
                        }
                        if let Some(column) = d.column {
                            detail["column"] = column.into();
                        }
                    }
                    world
                        .resource_mut::<EventLog>()
                        .push(tick, "script_error", None, None, detail);
                    self.failed.insert(path);
                }
            }
        }
    }
}

/// Runs one call into JavaScript and turns any failure into a message. A panic in engine
/// code under the call (a bug, or an engine function used where it cannot work) is caught
/// here, so it cannot unwind through the engine; rquickjs re-raises such panics when the
/// exception is read, so the exception text is read inside the guard too. Budget overruns
/// get the `script.budget` code.
fn guarded<R>(ctx: &Ctx<'_>, fuel: &AtomicU64, f: impl FnOnce() -> rquickjs::Result<R>) -> Result<R, String> {
    match catch_unwind(AssertUnwindSafe(|| f().map_err(|e| exception_text(ctx, e)))) {
        Ok(Ok(r)) => Ok(r),
        Ok(Err(text)) if fuel.load(Ordering::Relaxed) >= Cost::ALL => Err(over_budget(&text)),
        Ok(Err(text)) => Err(text),
        Err(payload) => {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "engine panic".into());
            Err(format!("script.engine_panic: {msg}"))
        }
    }
}

fn over_budget(text: &str) -> String {
    format!(
        "{}: the call ran past its work budget ({STEP_BUDGET} interrupt checks) and was stopped; look for an endless loop\n{text}",
        codes::BUDGET
    )
}

/// One call of a hook: its result, then the promise jobs it left. `stuck` is shared by the
/// calls of one stage ([`drain_jobs`]).
fn call_hook<'js>(
    ctx: &Ctx<'js>,
    fuel: &AtomicU64,
    stuck: &Cell<bool>,
    f: impl FnOnce() -> rquickjs::Result<Option<rquickjs::Array<'js>>>,
) -> Outcome {
    fuel.store(0, Ordering::Relaxed);
    let mut out = outcome(guarded(ctx, fuel, f));
    if fuel.load(Ordering::Relaxed) >= Cost::ALL {
        // The refusal of an engine call is an ordinary error, which the prelude reported
        // without the code, or the script caught.
        let text = out
            .error
            .take()
            .unwrap_or_else(|| "too much work in engine calls".into());
        out.error = Some(if text.starts_with(codes::BUDGET) {
            text
        } else {
            over_budget(&text)
        });
    }
    // The state and timers the hook left stay: only the work after it was stopped.
    if let Some(text) = drain_jobs(ctx, fuel, stuck) {
        out.error.get_or_insert(text);
    }
    out
}

/// Runs the first promise job in the queue; false when there is none. What a job throws is
/// dropped, as nobody waits for it.
///
/// rquickjs's own `drain_jobs` runs until the queue is empty. That never ends when a job always
/// leaves another, and jobs are too short to reach an interrupt check.
fn run_one_job(ctx: &Ctx<'_>) -> bool {
    let mut ran_in = std::ptr::null_mut();
    // SAFETY: `ctx` is only handed out while rquickjs holds the runtime's lock on this thread, so
    // its pointer and that of its runtime are alive and nobody else uses them. `ran_in` is
    // written before the call returns and not read: a runtime here has one context.
    let result = unsafe {
        let rt = qjs::JS_GetRuntime(ctx.as_raw().as_ptr());
        qjs::JS_ExecutePendingJob(rt, &raw mut ran_in)
    };
    if result < 0 {
        // Left in place, the next code to look for an exception would take it for its own.
        ctx.catch();
    }
    result != 0
}

/// Runs the promise jobs a call left, on a budget of their own, so the jobs of a call that
/// spent its budget still run and do not reach the next entity. Each is charged: a job is too
/// short to reach an interrupt check by itself. Past the budget this stops, sets `stuck` and
/// returns the error text. The queue then holds work that does not end, so while `stuck` is set
/// nothing is run from it, and [`ScriptHost::restart_if_stuck`] clears it after the stage.
fn drain_jobs(ctx: &Ctx<'_>, fuel: &AtomicU64, stuck: &Cell<bool>) -> Option<String> {
    if stuck.get() {
        return None;
    }
    fuel.store(0, Ordering::Relaxed);
    while run_one_job(ctx) {
        if fuel.fetch_add(Cost::JOB, Ordering::Relaxed) >= Cost::ALL {
            stuck.set(true);
            return Some(over_budget("work after an `await` did not end"));
        }
    }
    take_rejected(ctx)
}

/// The first promise rejection with no handler since the last call, as error text.
fn take_rejected(ctx: &Ctx<'_>) -> Option<String> {
    let take: Function = ctx.globals().get("__takeRejected").ok()?;
    match take.call::<_, Option<String>>(()) {
        Ok(text) => text,
        Err(_) => {
            ctx.catch();
            None
        }
    }
}

/// The bridge lock. A panic while it was held (caught by [`guarded`]) leaves it poisoned;
/// its data is still consistent (plain values), so poisoning is ignored.
fn bridge_lock(bridge: &Shared) -> MutexGuard<'_, Option<Lent>> {
    bridge.lock().unwrap_or_else(|p| p.into_inner())
}

impl ScriptHost {
    /// Bytes the script heap of this world uses now (QuickJS's own count).
    pub fn heap_bytes(&self) -> u64 {
        self.rt.memory_usage().memory_used_size.max(0) as u64
    }
}

/// Cost of every loaded script file of `world` since its scripts were loaded (a reload or a
/// restore starts again from zero), by `Script.path`; `None` if it runs no scripts. Wall
/// time of this machine: never read by a simulation, never hashed (decision 0364).
pub fn costs(world: &World) -> Option<&BTreeMap<String, FileCost>> {
    world.get_resource::<ScriptHost>().map(|h| &h.stage.costs)
}

/// Bytes the script heap of `world` uses, or `None` if it runs no scripts.
pub fn heap_bytes(world: &World) -> Option<u64> {
    world.get_resource::<ScriptHost>().map(ScriptHost::heap_bytes)
}

/// Runs `f` with the world of the current script call. Outside a hook (module top-level
/// code, a callback kept past its turn) no world is lent and the call throws
/// `script.no_world` (decision 0032: a load error at top level, a script error later).
fn in_world<R>(
    ctx: &Ctx<'_>,
    bridge: &Shared,
    f: impl FnOnce(&mut World, &mut Bridge) -> R,
) -> rquickjs::Result<R> {
    try_world(ctx, bridge, |world, br| Ok(f(world, br)))
}

/// [`in_world`] for calls that can throw themselves.
fn try_world<R>(
    ctx: &Ctx<'_>,
    bridge: &Shared,
    f: impl FnOnce(&mut World, &mut Bridge) -> rquickjs::Result<R>,
) -> rquickjs::Result<R> {
    // Scripts run on one thread, so the lock is only ever taken here by an engine call made
    // inside another one: a getter in a value that call is reading. Waiting would never end.
    let mut guard = match bridge.try_lock() {
        Ok(g) => g,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) => {
            return Err(throw(
                ctx,
                "script.bad_value: a getter in a value given to an engine call cannot make engine calls; give it plain values".into(),
            ));
        }
    };
    let Some(Lent { world, bridge }) = guard.as_mut() else {
        return Err(throw(
            ctx,
            "script.no_world: engine calls work only inside hooks".into(),
        ));
    };
    bridge.charge(Cost::CALL);
    if bridge.fuel.load(Ordering::Relaxed) >= Cost::ALL {
        // The script may catch this; the interpreter's next check then ends it for good.
        return Err(throw(ctx, "too much work in engine calls".into()));
    }
    f(world, bridge)
}

fn throw(ctx: &Ctx<'_>, msg: String) -> rquickjs::Error {
    Exception::throw_message(ctx, &msg)
}

/// `Entity.playClip` / `blendClip` / `stopClip` / `setBlend` / `playOverlay` / `stopOverlay`:
/// the same changes as the `anim_play`, `anim_blend`, `anim_stop`, `anim_space` and
/// `anim_overlay` operations (one implementation, in `engine-anim`). Unknown clips throw `anim.unknown_clip`.
fn animate(world: &mut World, e: Entity, json: &str) -> Result<(), String> {
    use engine_anim::{AnimOverlays, Animator, BlendSpaces, Rigs};
    let v: serde_json::Value =
        serde_json::from_str(json).map_err(|err| format!("script.bad_value: {err}"))?;
    let num = |k: &str, d: f64| v.get(k).and_then(serde_json::Value::as_f64).unwrap_or(d) as f32;
    let looping = v
        .get("looping")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(true);
    let op = v.get("op").and_then(serde_json::Value::as_str);
    let clip = v.get("clip").and_then(serde_json::Value::as_str);
    if matches!(op, Some("set_param") | Some("trigger")) {
        return graph_param(world, e, &v, op == Some("trigger"));
    }
    let mut spaces = world.get::<BlendSpaces>(e).cloned();
    if op == Some("param") {
        let space = v.get("space").and_then(serde_json::Value::as_str).unwrap_or("");
        let rate = v
            .get("rate")
            .and_then(serde_json::Value::as_f64)
            .map(|r| r as f32);
        let s = spaces.get_or_insert_with(BlendSpaces::default);
        if !s.set_param(space, num("x", 0.0), num("y", 0.0), rate) {
            return Err(format!(
                "anim.unknown_space: this entity has no blend space `{space}` (define it with anim_space)"
            ));
        }
        world.entity_mut(e).insert(s.clone());
        return Ok(());
    }
    if let Some(clip) = clip {
        let model = world
            .get::<engine_core::spatial::Model>(e)
            .ok_or_else(|| "anim.no_model: this entity has no Model".to_string())?;
        let rig = world
            .get_resource::<Rigs>()
            .and_then(|r| r.0.get(&model.asset))
            .ok_or_else(|| {
                format!(
                    "anim.asset: `{}` was not loaded as an animated model",
                    model.asset
                )
            })?;
        if let Some(missing) = engine_anim::blend::missing_clip(rig, spaces.as_ref(), clip) {
            let names: Vec<&str> = rig.clips.iter().map(|c| c.name.as_str()).collect();
            return Err(format!(
                "anim.unknown_clip: `{}` has no clip `{missing}` (clips: {})",
                model.asset,
                names.join(", ")
            ));
        }
    }
    if matches!(op, Some("overlay") | Some("overlay_stop")) {
        let name = v
            .get("name")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("overlay");
        let mut overlays = world.get::<AnimOverlays>(e).cloned().unwrap_or_default();
        let fade = num("fade", 0.2);
        let ov = overlays.entry(name);
        if op == Some("overlay_stop") {
            ov.set_weight(0.0, fade);
            ov.stop(None, fade);
        } else {
            if let Some(mask) = v.get("mask").and_then(serde_json::Value::as_array) {
                ov.mask = mask
                    .iter()
                    .filter_map(|m| m.as_str().map(str::to_string))
                    .collect();
            }
            if let Some(a) = v.get("additive").and_then(serde_json::Value::as_bool) {
                ov.additive = a;
            }
            ov.set_weight(num("weight", 1.0), fade);
            if let Some(c) = clip {
                ov.play(c, fade, num("speed", 1.0), looping);
            }
        }
        world.entity_mut(e).insert(overlays);
        if world.get::<Animator>(e).is_none() {
            world.entity_mut(e).insert(Animator::default());
        }
        return Ok(());
    }
    let mut animator = world.get::<Animator>(e).cloned().unwrap_or_default();
    match (op, clip) {
        (Some("play"), Some(c)) => animator.play(c, num("fade", 0.2), num("speed", 1.0), looping),
        (Some("blend"), Some(c)) => animator.blend(
            c,
            num("weight", 1.0),
            num("fade", 0.2),
            num("speed", 1.0),
            looping,
        ),
        (Some("stop"), c) => animator.stop(c, num("fade", 0.2)),
        _ => return Err("script.bad_value: unknown animation call".into()),
    }
    world.entity_mut(e).insert(animator);
    Ok(())
}

/// `Entity.setParam` / `trigger`: one value of the entity's `AnimParams` (decision 0451). Unknown parameters throw `anim.unknown_param`.
fn graph_param(world: &mut World, e: Entity, v: &serde_json::Value, trigger: bool) -> Result<(), String> {
    use engine_anim::{AnimGraph, AnimParams, Graphs};
    let name = v.get("name").and_then(serde_json::Value::as_str).unwrap_or("");
    let value = if trigger {
        1.0
    } else {
        match v.get("value").and_then(serde_json::Value::as_f64) {
            Some(f) => f as f32,
            None => {
                return Err(format!(
                    "script.bad_value: parameter `{name}` takes a number or a boolean"
                ));
            }
        }
    };
    let file = world
        .get::<AnimGraph>(e)
        .map(|g| g.file.as_str())
        .ok_or_else(|| "anim.no_graph: this entity has no AnimGraph".to_string())?;
    let graph = world
        .get_resource::<Graphs>()
        .and_then(|g| g.0.get(file))
        .map(std::sync::Arc::clone)
        .ok_or_else(|| format!("anim.graph_file: `{file}` was not loaded as an animation graph"))?;
    let mut params = world.get::<AnimParams>(e).cloned().unwrap_or_default();
    engine_anim::graph::set_param(&graph, &mut params, name, value)?;
    world.entity_mut(e).insert(params);
    Ok(())
}

/// Native functions behind the prelude, the deterministic math, and the removed globals.
fn install<'js>(ctx: &Ctx<'js>, bridge: &Shared) -> rquickjs::Result<()> {
    let g = ctx.globals();
    for name in ["Date", "WeakRef", "FinalizationRegistry", "performance"] {
        g.remove(name)?;
    }
    let math: Object = g.get("Math")?;
    math.remove("random")?;
    macro_rules! math1 {
        ($($name:literal => $f:path),* $(,)?) => {
            $( math.set($name, Function::new(ctx.clone(), |x: f64| $f(x))?)?; )*
        };
    }
    math1! {
        "sin" => libm::sin, "cos" => libm::cos, "tan" => libm::tan,
        "asin" => libm::asin, "acos" => libm::acos, "atan" => libm::atan,
        "sinh" => libm::sinh, "cosh" => libm::cosh, "tanh" => libm::tanh,
        "asinh" => libm::asinh, "acosh" => libm::acosh, "atanh" => libm::atanh,
        "exp" => libm::exp, "expm1" => libm::expm1, "log" => libm::log, "log1p" => libm::log1p,
        "log2" => libm::log2, "log10" => libm::log10, "cbrt" => libm::cbrt,
    }
    math.set(
        "atan2",
        Function::new(ctx.clone(), |y: f64, x: f64| libm::atan2(y, x))?,
    )?;
    math.set("pow", Function::new(ctx.clone(), |x: f64, y: f64| js_pow(x, y))?)?;
    math.set(
        "hypot",
        Function::new(ctx.clone(), |args: rquickjs::function::Rest<f64>| {
            args.0.iter().fold(0.0, |acc: f64, &v| libm::hypot(acc, v))
        })?,
    )?;

    let h = Object::new(ctx.clone())?;
    let b = Arc::clone(bridge);
    h.set(
        "get",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: f64, name: JsStr<'js>| -> rquickjs::Result<Option<String>> {
                try_world(&ctx, &b, |world, br| {
                    if game::declared(world, &name) {
                        let e = br.ids.get(&(id as u64));
                        return Ok(e.and_then(|&e| game::get(world, e, &name).flatten()));
                    }
                    let entry = component(&ctx, &br.registry, &name)?;
                    let Some(&e) = br.ids.get(&(id as u64)) else {
                        return Ok(None);
                    };
                    Ok(entry
                        .get(world, Some(e))
                        .map(|v| br.registry.to_json(v.as_partial_reflect()).to_string()))
                })
            },
        )?,
    )?;
    // Another entity's `self.state` text as it is, without the component's JSON wrapper: the
    // script side keeps one parse per text and reuses it while the text stays the same.
    let b = Arc::clone(bridge);
    h.set(
        "state",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: f64| -> rquickjs::Result<Option<rquickjs::String<'js>>> {
                try_world(&ctx, &b, |world, br| {
                    let Some(&e) = br.ids.get(&(id as u64)) else {
                        return Ok(None);
                    };
                    match world.get::<ScriptState>(e) {
                        Some(s) => rquickjs::String::from_str(ctx.clone(), &s.data).map(Some),
                        None => Ok(None),
                    }
                })
            },
        )?,
    )?;
    // Plans (decision 0271): a component type made of numbers and booleans is read as leaves
    // in a shared `Float64Array`, and an object literal made for its shape builds the script
    // value. `plan` gives [index, make body]; `read` writes the leaves.
    type Plans = Arc<Mutex<Vec<(&'static str, Arc<convert::Plan>)>>>;
    let plans: Plans = Arc::default();
    let (b, table) = (Arc::clone(bridge), Arc::clone(&plans));
    h.set(
        "plan",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, name: JsStr<'js>| -> rquickjs::Result<Value<'js>> {
                try_world(&ctx, &b, |_, br| {
                    // Null: not a component (not remembered by the caller). False: no plan.
                    let Some(entry) = br.registry.get(&name).filter(|e| e.kind == Kind::Component) else {
                        return Ok(Value::new_null(ctx.clone()));
                    };
                    let Some(plan) = convert::plan(entry.info, br.registry.type_registry()) else {
                        return Ok(Value::new_bool(ctx.clone(), false));
                    };
                    let out = rquickjs::Array::new(ctx.clone())?;
                    let mut table = table.lock().unwrap_or_else(|p| p.into_inner());
                    out.set(0, table.len() as f64)?;
                    out.set(1, plan.make.as_str())?;
                    table.push((entry.name, Arc::new(plan)));
                    Ok(out.into_value())
                })
            },
        )?,
    )?;
    let planned = |table: &Mutex<Vec<(&'static str, Arc<convert::Plan>)>>, index: f64| {
        table
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(index as usize)
            .cloned()
    };
    // 1: leaves written; 0: no such entity or component; -1: take the general path.
    let (b, table) = (Arc::clone(bridge), plans);
    h.set(
        "read",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64, index: f64, buf: TypedArray<'js, f64>| -> rquickjs::Result<i32> {
                in_world(&ctx, &b, |world, br| {
                    let Some((name, plan)) = planned(&table, index) else {
                        return -1;
                    };
                    let value = br
                        .ids
                        .get(&(id as u64))
                        .and_then(|&e| br.registry.get(name)?.get(world, Some(e)));
                    let Some(value) = value else {
                        return 0;
                    };
                    let mut leaves = [0.0; convert::PLAN_LEAVES];
                    let leaves = &mut leaves[..plan.leaves()];
                    if plan.read(value.as_partial_reflect(), leaves).is_none() {
                        return -1;
                    }
                    copy_out(&buf, leaves);
                    1
                })
            },
        )?,
    )?;
    // `Entity.get` without JSON text (decision 0271); the text path when the direct one
    // declines.
    let b = Arc::clone(bridge);
    h.set(
        "get_value",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: f64, name: JsStr<'js>| -> rquickjs::Result<Value<'js>> {
                try_world(&ctx, &b, |world, br| {
                    // A declared component (decision 0366): its JSON, parsed.
                    if game::declared(world, &name) {
                        let text = br
                            .ids
                            .get(&(id as u64))
                            .and_then(|&e| game::get(world, e, &name).flatten());
                        return match text {
                            Some(t) => ctx.json_parse(t),
                            None => Ok(Value::new_undefined(ctx.clone())),
                        };
                    }
                    let entry = component(&ctx, &br.registry, &name)?;
                    let value = br.ids.get(&(id as u64)).and_then(|&e| entry.get(world, Some(e)));
                    let Some(value) = value else {
                        return Ok(Value::new_undefined(ctx.clone()));
                    };
                    let value = value.as_partial_reflect();
                    match convert::to_js(&ctx, &br.registry, value) {
                        Some(v) => Ok(v),
                        None => ctx.json_parse(br.registry.to_json(value).to_string()),
                    }
                })
            },
        )?,
    )?;
    // `Entity.set` without JSON text. False: nothing was done and the caller takes the text
    // path (`set`), which also words every refusal.
    let b = Arc::clone(bridge);
    h.set(
        "set_value",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  id: f64,
                  name: JsStr<'js>,
                  value: Value<'js>,
                  plain: Object<'js>|
                  -> rquickjs::Result<bool> {
                let done = in_world(&ctx, &b, |world, br| {
                    let Some(entry) = br.registry.get(&name).filter(|e| e.kind == Kind::Component) else {
                        return false;
                    };
                    let Some(&e) = br.ids.get(&(id as u64)) else {
                        return false;
                    };
                    // The plain case first: written over a copy, field by field.
                    let copy = entry
                        .get(world, Some(e))
                        .and_then(|now| entry.from_reflect(now.as_partial_reflect()));
                    if let Some(mut copy) = copy
                        && convert::patch(copy.as_partial_reflect_mut(), &value, &plain, &br.registry)
                            .is_some()
                    {
                        // A value the type's own rule refuses takes the text path, which
                        // words the refusal (decision 0344).
                        if entry.check(copy.as_mut()).is_err() {
                            return false;
                        }
                        // False on a failed insert: the text path then words the refusal.
                        return entry.insert(world, Some(e), copy).is_ok();
                    }
                    let Some(json) = convert::from_js(&value, &plain) else {
                        return false;
                    };
                    let Ok(boxed) = br.registry.from_json(entry, &json) else {
                        return false;
                    };
                    entry.insert(world, Some(e), boxed).is_ok()
                })?;
                if !done && ctx.has_exception() {
                    // A getter in the value threw. The text path reads it again, outside the
                    // call, and says what is wrong if it still throws.
                    ctx.catch();
                }
                Ok(done)
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "set",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64, name: String, json: String| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    br.charge(json.len() as u64 / Cost::TEXT);
                    let declared = game::declared(world, &name);
                    let entry = match declared {
                        true => None,
                        false => Some(component(&ctx, &br.registry, &name)?),
                    };
                    let Some(&e) = br.ids.get(&(id as u64)) else {
                        return Err(throw(
                            &ctx,
                            format!("script.no_entity: entity {id} does not exist"),
                        ));
                    };
                    let value: serde_json::Value = serde_json::from_str(&json)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))?;
                    let Some(entry) = entry else {
                        return match game::set(world, e, &name, &value) {
                            Some(Ok(())) | None => Ok(()),
                            Some(Err(msg)) => Err(throw(&ctx, msg)),
                        };
                    };
                    let boxed = br.registry.from_json(entry, &value).map_err(|err| {
                        throw(
                            &ctx,
                            format!("script.bad_value: `{name}` does not accept {value}: {err}"),
                        )
                    })?;
                    entry
                        .insert(world, Some(e), boxed)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))
                })
            },
        )?,
    )?;
    // The entity's waiting messages as text, read without a type lookup: every turn asks.
    let b = Arc::clone(bridge);
    h.set(
        "inbox",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: f64| -> rquickjs::Result<Option<rquickjs::String<'js>>> {
                // Made as a script string straight from the component: no Rust copy.
                try_world(&ctx, &b, |world, br| {
                    let Some(i) = br
                        .ids
                        .get(&(id as u64))
                        .and_then(|&e| world.get::<ScriptInbox>(e))
                    else {
                        return Ok(None);
                    };
                    rquickjs::String::from_str(ctx.clone(), &i.data).map(Some)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "has",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: f64, name: JsStr<'js>| -> rquickjs::Result<bool> {
                try_world(&ctx, &b, |world, br| {
                    if game::declared(world, &name) {
                        let e = br.ids.get(&(id as u64));
                        return Ok(e.is_some_and(|&e| game::has(world, e, &name) == Some(true)));
                    }
                    let entry = component(&ctx, &br.registry, &name)?;
                    Ok(br
                        .ids
                        .get(&(id as u64))
                        .is_some_and(|&e| entry.get(world, Some(e)).is_some()))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "anim",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64, json: String| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    let Some(&e) = br.ids.get(&(id as u64)) else {
                        return Err(throw(
                            &ctx,
                            format!("script.no_entity: entity {id} does not exist"),
                        ));
                    };
                    animate(world, e, &json).map_err(|msg| throw(&ctx, msg))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "exists",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, id: f64| {
            in_world(&ctx, &b, |_, br| br.ids.contains_key(&(id as u64)))
        })?,
    )?;
    // Inactive entities (decision 0342): `active` is true when the entity is not off;
    // `set_active` adds or removes `Inactive`, which takes effect after the script stage.
    let b = Arc::clone(bridge);
    h.set(
        "active",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, id: f64| {
            in_world(&ctx, &b, |world, br| {
                br.ids
                    .get(&(id as u64))
                    .is_some_and(|&e| !engine_core::active::is_off(world, e))
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "set_active",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, id: f64, on: bool| {
            try_world(&ctx, &b, |world, br| {
                let Some(&e) = br.ids.get(&(id as u64)) else {
                    return Err(throw(
                        &ctx,
                        format!("script.no_entity: entity {id} does not exist"),
                    ));
                };
                let has = world.get::<Inactive>(e).is_some();
                if on && has {
                    world.entity_mut(e).remove::<Inactive>();
                } else if !on && !has {
                    world.entity_mut(e).insert(Inactive);
                }
                Ok(())
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "name",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: f64| -> rquickjs::Result<Option<rquickjs::String<'js>>> {
                try_world(&ctx, &b, |world, br| {
                    let Some(n) = br.ids.get(&(id as u64)).and_then(|&e| world.get::<SceneName>(e)) else {
                        return Ok(None);
                    };
                    rquickjs::String::from_str(ctx.clone(), &n.0).map(Some)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "find",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: JsStr<'js>| {
            in_world(&ctx, &b, |_, br| br.names.get(name.as_str()).map(|id| *id as f64))
        })?,
    )?;
    // Tags and children (decision 0344). Ids come out ascending: `ids` is ordered by id.
    let b = Arc::clone(bridge);
    h.set(
        "tagged",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, tag: JsStr<'js>| -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, br| {
                    br.charge_scan();
                    br.ids
                        .iter()
                        .filter(|(_, e)| world.get::<Tags>(**e).is_some_and(|t| t.has(tag.as_str())))
                        .map(|(id, _)| *id as f64)
                        .collect()
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "has_tag",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, id: f64, tag: JsStr<'js>| {
            in_world(&ctx, &b, |world, br| {
                br.ids
                    .get(&(id as u64))
                    .and_then(|&e| world.get::<Tags>(e))
                    .is_some_and(|t| t.has(tag.as_str()))
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "parent",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, id: f64| {
            in_world(&ctx, &b, |world, br| {
                br.ids
                    .get(&(id as u64))
                    .and_then(|&e| world.get::<ChildOf>(e))
                    .map(|c| c.parent.0)
                    .filter(|p| br.ids.contains_key(p))
                    .map(|p| p as f64)
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "children",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64| -> rquickjs::Result<Vec<f64>> {
                let id = id as u64;
                in_world(&ctx, &b, |world, br| {
                    br.charge_scan();
                    br.ids
                        .iter()
                        .filter(|(_, e)| world.get::<ChildOf>(**e).is_some_and(|c| c.parent.0 == id))
                        .map(|(child, _)| *child as f64)
                        .collect()
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "query",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, name: JsStr<'js>| -> rquickjs::Result<Vec<f64>> {
                try_world(&ctx, &b, |world, br| {
                    br.charge_scan();
                    if game::declared(world, &name) {
                        return Ok(br
                            .ids
                            .iter()
                            .filter(|(_, e)| game::has(world, **e, &name) == Some(true))
                            .map(|(id, _)| *id as f64)
                            .collect());
                    }
                    let entry = component(&ctx, &br.registry, &name)?;
                    Ok(br
                        .ids
                        .iter()
                        .filter(|(_, e)| entry.get(world, Some(**e)).is_some())
                        .map(|(id, _)| *id as f64)
                        .collect())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "resource",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, name: JsStr<'js>| -> rquickjs::Result<Option<String>> {
                try_world(&ctx, &b, |world, br| {
                    let entry = br
                        .registry
                        .get(&name)
                        .filter(|e| e.kind == Kind::Resource)
                        .ok_or_else(|| {
                            throw(
                                &ctx,
                                format!("script.unknown_resource: `{}` is not a resource", name.as_str()),
                            )
                        })?;
                    Ok(entry
                        .get(world, None)
                        .map(|v| br.registry.to_json(v.as_partial_reflect()).to_string()))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "tick",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
            // Game time, or the tick counter on a `WhilePaused` entity (decision 0340).
            in_world(&ctx, &b, |w, br| {
                engine_core::time::script_tick(w, br.ids.get(&br.current).copied()) as f64
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "dt",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
            in_world(&ctx, &b, |w, _| {
                w.get_resource::<FixedStep>().map_or(DEFAULT_DT, |s| s.dt) as f64
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "rand",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
            in_world(&ctx, &b, |w, _| {
                w.get_resource_mut::<SimRng>()
                    .map_or(0.0, |mut r| r.next_f32() as f64)
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "action",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: JsStr<'js>| {
            action(&ctx, &b, &name, |a, n| a.value(n) as f64)
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "pressed",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: JsStr<'js>| {
            action(&ctx, &b, &name, |a, n| a.pressed(n))
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "just_pressed",
        Function::new(ctx.clone(), move |ctx: Ctx<'js>, name: JsStr<'js>| {
            action(&ctx, &b, &name, |a, n| a.just_pressed(n))
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "emit",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, kind: JsStr<'js>, detail: Opt<String>| {
                event(
                    &ctx,
                    &b,
                    &kind,
                    detail.0.as_ref().map_or(0, String::len),
                    detail
                        .0
                        .and_then(|d| serde_json::from_str(&d).ok())
                        .unwrap_or_default(),
                )
            },
        )?,
    )?;
    // `engine.listen` / `engine.unlisten` (decision 0367): on the entity whose turn it is.
    let b = Arc::clone(bridge);
    h.set(
        "listen",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, kind: String, on: bool| {
            try_world(&ctx, &b, |world, br| {
                let Some(&e) = br.ids.get(&br.current) else {
                    return Err(throw(
                        &ctx,
                        "script.no_entity: listen is called from a script's own turn".into(),
                    ));
                };
                listen::set(world, e, &kind, on).map_err(|msg| throw(&ctx, msg))
            })
        })?,
    )?;
    // `engine.command` (TLS-6, decision 0638): adds a command to the development console and
    // makes this entity hear the event the console sends when it is typed. Without a console
    // (a release package) the list is never read, so it is harmless.
    let b = Arc::clone(bridge);
    h.set(
        "command",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, name: String, help: String| {
            try_world(&ctx, &b, |world, br| {
                let Some(&e) = br.ids.get(&br.current) else {
                    return Err(throw(
                        &ctx,
                        "script.no_entity: command is called from a script's own turn".into(),
                    ));
                };
                let mut list =
                    world.get_resource_or_insert_with(engine_core::console::ConsoleCommands::default);
                list.add(&name, &help)
                    .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                listen::set(world, e, engine_core::console::COMMAND_EVENT, true)
                    .map_err(|msg| throw(&ctx, msg))
            })
        })?,
    )?;
    // `engine.debug.*` (TLS-2, decision 0631): write-only shapes for `observe_screenshot`
    // `debug: ["script"]`. Without the `DebugShapes` resource (a packaged game) it does nothing.
    let b = Arc::clone(bridge);
    h.set(
        "debug_shape",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, kind: String, json: String| {
            in_world(&ctx, &b, |world, _| debug_shape(world, &kind, &json))
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "log",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, message: String| {
            event(
                &ctx,
                &b,
                "script_log",
                message.len(),
                serde_json::json!({ "message": message }),
            )
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "spawn",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  json: String,
                  name: Option<String>,
                  state: Option<String>|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, br| {
                    let comps: serde_json::Value = serde_json::from_str(&json)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))?;
                    let serde_json::Value::Object(comps) = comps else {
                        return Err(throw(
                            &ctx,
                            "script.bad_value: spawn takes an object of components".into(),
                        ));
                    };
                    spawn(&ctx, world, br, comps, name, state).map(|id| id as f64)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "clone",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  source: f64,
                  json: String,
                  name: Option<String>,
                  state: Option<String>|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, br| {
                    let Some(&e) = br.ids.get(&(source as u64)) else {
                        return Err(throw(
                            &ctx,
                            format!("script.no_entity: entity {source} does not exist"),
                        ));
                    };
                    let overrides: serde_json::Value = serde_json::from_str(&json)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))?;
                    let serde_json::Value::Object(overrides) = overrides else {
                        return Err(throw(
                            &ctx,
                            "script.bad_value: clone overrides must be an object of components".into(),
                        ));
                    };
                    let mut comps = serde_json::Map::new();
                    for entry in br.registry.of_kind(Kind::Component) {
                        // A copy starts fresh: its own `start`, no timers, not marked for removal.
                        if NOT_CLONED.contains(&entry.name) {
                            continue;
                        }
                        if let Some(v) = entry.get(world, Some(e)) {
                            comps.insert(
                                entry.name.to_string(),
                                br.registry.to_json(v.as_partial_reflect()),
                            );
                        }
                    }
                    comps.extend(overrides);
                    let name = name.or_else(|| world.get::<SceneName>(e).map(|n| n.0.clone()));
                    spawn(&ctx, world, br, comps, name, state).map(|id| id as f64)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "spawn_prefab",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  file: String,
                  at: String,
                  overrides: String,
                  name: Option<String>,
                  state: Option<String>|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, br| {
                    spawn_prefab(&ctx, world, br, &file, &at, &overrides, name, state).map(|id| id as f64)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "destroy",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64, after_ticks: f64| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    let Some(&e) = br.ids.get(&(id as u64)) else {
                        return Err(throw(
                            &ctx,
                            format!("script.no_entity: entity {id} does not exist"),
                        ));
                    };
                    // `DestroyAt` counts game time (decision 0340).
                    let now = engine_core::time::game_tick(world);
                    let at = now + after_ticks.max(0.0) as u64;
                    // The earliest removal wins (Unity's Destroy behaves the same way).
                    let at = world.get::<DestroyAt>(e).map_or(at, |d| d.tick.min(at));
                    world.entity_mut(e).insert(DestroyAt { tick: at });
                    Ok(())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "raycast",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  o: Vec<f64>,
                  d: Vec<f64>,
                  max: f64,
                  exclude: Option<f64>|
                  -> rquickjs::Result<Option<String>> {
                in_world(&ctx, &b, |world, _| {
                    let v = |a: &[f64]| [0, 1, 2].map(|i| a.get(i).copied().unwrap_or(0.0) as f32);
                    let hit = if let Some(first) = world.get_resource::<engine_core::module::RayFirstQuery>()
                    {
                        // Physics is loaded: solid tiles stop the ray too (decision 0446).
                        let filter = QueryFilter {
                            exclude: exclude.map(|e| e as u64),
                            skip_sensors: true,
                            layers: 0,
                        };
                        (first.0)(world, v(&o), v(&d), max as f32, filter)?
                    } else {
                        let caster = world.get_resource::<RayCaster>().copied()?;
                        let filter = RayFilter {
                            exclude: exclude.map(|e| e as u64),
                            skip_sensors: true,
                        };
                        (caster.0)(world, v(&o), v(&d), max as f32, filter)?
                    };
                    Some(hit_json(hit).to_string())
                })
            },
        )?,
    )?;
    // `engine.time` (decision 0357): tick, game tick, game seconds, paused, speed asked and
    // its limit. Never the speed reached: it differs between machines and would desync.
    let b = Arc::clone(bridge);
    h.set(
        "time_info",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| -> rquickjs::Result<Vec<f64>> {
            in_world(&ctx, &b, |world, _| {
                let t = engine_core::time::info(world);
                vec![
                    t.tick as f64,
                    t.game_tick as f64,
                    t.game_seconds,
                    if t.paused { 1.0 } else { 0.0 },
                    t.asked,
                    f64::from(t.max_scale),
                ]
            })
        })?,
    )?;
    // `engine.screenRay` and `engine.worldToScreen` (decision 0512): from the recorded pointer
    // and window aspect and the camera's components, so they replay like the pointer itself.
    let b = Arc::clone(bridge);
    h.set(
        "pointer",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| -> rquickjs::Result<Vec<f64>> {
            in_world(&ctx, &b, |world, _| {
                let p = pointer::read(world.get_resource::<ActionState>());
                let inside = if p.inside { 1.0 } else { 0.0 };
                vec![
                    f64::from(p.x),
                    f64::from(p.y),
                    inside,
                    p.hover as f64,
                    f64::from(p.aspect),
                ]
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "screen_ray",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, x: f64, y: f64, camera: Option<f64>| -> rquickjs::Result<Option<String>> {
                in_world(&ctx, &b, |world, _| {
                    let (x, y) = (x as f32, y as f32);
                    let aspect = pointer::read(world.get_resource::<ActionState>()).aspect;
                    let cam = pointer::camera_frame(world, camera.map(|c| c as u64), x, y, aspect)?;
                    let ray = pointer::screen_ray(&cam, x, y);
                    let p = |a: [f32; 3]| serde_json::json!({ "x": a[0], "y": a[1], "z": a[2] });
                    Some(
                        serde_json::json!({ "origin": p(ray.origin), "direction": p(ray.direction) })
                            .to_string(),
                    )
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "world_to_screen",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, at: Vec<f64>, camera: Option<f64>| -> rquickjs::Result<Option<String>> {
                in_world(&ctx, &b, |world, _| {
                    let aspect = pointer::read(world.get_resource::<ActionState>()).aspect;
                    // No pointer place picks the view: the first camera of the whole window.
                    let cam = pointer::camera_frame(world, camera.map(|c| c as u64), -1.0, -1.0, aspect)?;
                    let at = [0, 1, 2].map(|i| at.get(i).copied().unwrap_or(0.0) as f32);
                    let s = pointer::world_to_screen(&cam, at);
                    Some(
                        serde_json::json!({ "x": s.x, "y": s.y, "depth": s.depth, "inFront": s.in_front })
                            .to_string(),
                    )
                })
            },
        )?,
    )?;
    // `engine.ease` and `engine.curve` (decision 0352): pure functions of the core module, so
    // a script samples exactly what the `Tweens` system writes.
    h.set(
        "ease",
        Function::new(ctx.clone(), |ctx: Ctx<'_>, name: JsStr<'_>, t: f64| -> rquickjs::Result<f64> {
            let easing = tween::Easing::from_name(name.as_str()).ok_or_else(|| {
                throw(
                    &ctx,
                    format!(
                        "script.bad_value: unknown easing `{}`; use one of Linear, QuadIn, QuadOut, QuadInOut, CubicIn, CubicOut, CubicInOut, BackIn, BackOut, BackInOut, BounceIn, BounceOut, BounceInOut, ElasticIn, ElasticOut, ElasticInOut",
                        name.as_str()
                    ),
                )
            })?;
            Ok(f64::from(tween::ease(easing, t as f32)))
        })?,
    )?;
    // `engine.noise2`, `noise3`, `fbm2` (decision 0353): pure functions of
    // `engine_core::noise`; job TypeScript calls the same ones, so results are bit-equal.
    h.set(
        "noise2",
        Function::new(
            ctx.clone(),
            |x: f64, y: f64, seed: Opt<f64>, kind: Opt<f64>| -> f64 {
                noise::noise2(
                    noise::Kind::from_number(kind.0.unwrap_or(1.0)),
                    noise::seed_of(seed.0.unwrap_or(0.0)),
                    x,
                    y,
                )
            },
        )?,
    )?;
    h.set(
        "noise3",
        Function::new(
            ctx.clone(),
            |x: f64, y: f64, z: f64, seed: Opt<f64>, kind: Opt<f64>| -> f64 {
                noise::noise3(
                    noise::Kind::from_number(kind.0.unwrap_or(1.0)),
                    noise::seed_of(seed.0.unwrap_or(0.0)),
                    x,
                    y,
                    z,
                )
            },
        )?,
    )?;
    h.set(
        "fbm2",
        Function::new(
            ctx.clone(),
            |x: f64,
             y: f64,
             seed: Opt<f64>,
             kind: Opt<f64>,
             octaves: Opt<f64>,
             lacunarity: Opt<f64>,
             gain: Opt<f64>|
             -> f64 {
                noise::fbm2(
                    noise::Kind::from_number(kind.0.unwrap_or(1.0)),
                    noise::seed_of(seed.0.unwrap_or(0.0)),
                    x,
                    y,
                    octaves.0.unwrap_or(4.0),
                    lacunarity.0.unwrap_or(2.0),
                    gain.0.unwrap_or(0.5),
                )
            },
        )?,
    )?;
    // Keys come flat as `[time, value, mode, ...]` (mode 0 step, 1 linear, 2 cubic).
    h.set(
        "curve_at",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'_>, flat: Vec<f64>, t: f64| -> rquickjs::Result<f64> {
                let keys = (0..flat.len() / 3)
                    .map(|i| tween::CurveKey {
                        t: flat[3 * i] as f32,
                        v: flat[3 * i + 1] as f32,
                        mode: match flat[3 * i + 2] as u8 {
                            0 => tween::CurveMode::Step,
                            2 => tween::CurveMode::Cubic,
                            _ => tween::CurveMode::Linear,
                        },
                    })
                    .collect();
                let curve =
                    tween::Curve::new(keys).map_err(|e| throw(&ctx, format!("script.bad_value: {e}")))?;
                Ok(f64::from(curve.at(t as f32)))
            },
        )?,
    )?;
    // `engine.tile` and `engine.setTile` (decision 0440): offered by the tile map module
    // through `TileAccess`, so scripts do not depend on it. An empty string: no such cell.
    let b = Arc::clone(bridge);
    h.set(
        "tile",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, map: f64, x: f64, y: f64, layer: f64| -> rquickjs::Result<String> {
                in_world(&ctx, &b, |world, br| {
                    let access = world.get_resource::<TileAccess>().copied();
                    let cell = match (access, br.ids.get(&(map as u64))) {
                        (Some(a), Some(&e)) => {
                            (a.get)(world, e, layer as usize, x.floor() as i64, y.floor() as i64)
                        }
                        _ => None,
                    };
                    cell.map(String::from).unwrap_or_default()
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "set_tile",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, map: f64, x: f64, y: f64, c: String, layer: f64| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    let Some(access) = world.get_resource::<TileAccess>().copied() else {
                        return Err(throw(
                            &ctx,
                            "script.no_module: tile maps need the tilemap module".into(),
                        ));
                    };
                    let Some(&e) = br.ids.get(&(map as u64)) else {
                        return Err(throw(&ctx, format!("script.no_entity: no entity {map}")));
                    };
                    let mut chars = c.chars();
                    let (Some(ch), None) = (chars.next(), chars.next()) else {
                        return Err(throw(
                            &ctx,
                            format!("script.bad_value: setTile takes one character, not {c:?}"),
                        ));
                    };
                    (access.set)(world, e, layer as usize, x.floor() as i64, y.floor() as i64, ch)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: setTile: {m}")))
                })
            },
        )?,
    )?;
    // `engine.pathAt` (decision 0426): offered by the path module through `PathAccess`, so
    // scripts do not depend on it. Empty: no such path. Position, direction, length.
    let b = Arc::clone(bridge);
    h.set(
        "path_at",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, path: f64, distance: f64| -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, br| {
                    let access = world.get_resource::<PathAccess>().copied();
                    let point = match (access, br.ids.get(&(path as u64))) {
                        (Some(a), Some(&e)) => (a.at)(world, e, distance),
                        _ => None,
                    };
                    point.map_or_else(Vec::new, |p| {
                        let mut out: Vec<f64> = p
                            .position
                            .iter()
                            .chain(&p.tangent)
                            .map(|x| f64::from(*x))
                            .collect();
                        out.push(p.length);
                        out
                    })
                })
            },
        )?,
    )?;
    // `engine.cells` (decision 0377): offered by the world cells module through `CellAccess`,
    // so scripts do not depend on it. Without the module every cell is "unloaded", a point
    // is in no cell (null) and in no band (-1, null in the prelude).
    let b = Arc::clone(bridge);
    h.set(
        "cell_state",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, x: f64, z: f64| -> rquickjs::Result<&'static str> {
                in_world(&ctx, &b, |world, _| {
                    world
                        .get_resource::<CellAccess>()
                        .copied()
                        .map_or(CellState::Unloaded, |a| {
                            (a.state)(world, x.floor() as i32, z.floor() as i32)
                        })
                        .as_str()
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "cell_at",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, x: f64, y: f64, z: f64| -> rquickjs::Result<String> {
                in_world(&ctx, &b, |world, _| {
                    let at = world
                        .get_resource::<CellAccess>()
                        .copied()
                        .and_then(|a| (a.cell_of)(world, [x as f32, y as f32, z as f32]));
                    match at {
                        Some((cx, cz)) => format!("{{\"x\":{cx},\"z\":{cz}}}"),
                        None => "null".to_string(),
                    }
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "cell_band",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, x: f64, y: f64, z: f64| -> rquickjs::Result<f64> {
                in_world(&ctx, &b, |world, _| {
                    world
                        .get_resource::<CellAccess>()
                        .copied()
                        .and_then(|a| (a.band)(world, [x as f32, y as f32, z as f32]))
                        .map_or(-1.0, f64::from)
                })
            },
        )?,
    )?;
    // Cell positions (decision 0379): the cell size, and the exact vector between two
    // entities however far out they are. Splitting and joining places is done in the prelude
    // (JavaScript numbers are 64-bit, exact for any place in a world of cells).
    let b = Arc::clone(bridge);
    h.set(
        "cell_size",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| -> rquickjs::Result<f64> {
            in_world(&ctx, &b, |world, _| {
                engine_core::frame::cell_m(world).map_or(0.0, f64::from)
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "cell_relative",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, from: f64, to: f64| -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, br| {
                    let (Some(&a), Some(&b)) = (br.ids.get(&(from as u64)), br.ids.get(&(to as u64))) else {
                        return Vec::new();
                    };
                    engine_core::frame::relative(world, a, b)
                        .map_or_else(Vec::new, |v| v.iter().map(|c| f64::from(*c)).collect())
                })
            },
        )?,
    )?;
    // `engine.fluid*` (decision 0719): offered by the fluid module through `FluidAccess`, so
    // scripts do not depend on it. Reads give nothing without a field; edits throw.
    let b = Arc::clone(bridge);
    h.set(
        "fluid_sample",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, x: f64, z: f64| -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, _| {
                    let access = world.get_resource::<FluidAccess>().copied();
                    access
                        .and_then(|a| (a.sample)(world, x as f32, z as f32))
                        .map_or_else(Vec::new, |[d, s]| vec![f64::from(d), f64::from(s)])
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "fluid_volume",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, kind: String, x: f64, z: f64, r: f64| -> rquickjs::Result<f64> {
                in_world(&ctx, &b, |world, _| {
                    let access = world.get_resource::<FluidAccess>().copied();
                    access.map_or(0.0, |a| (a.volume)(world, &kind, [x as f32, z as f32, r as f32]))
                })
            },
        )?,
    )?;
    for (name, adding) in [("fluid_add", true), ("fluid_remove", false)] {
        let b = Arc::clone(bridge);
        h.set(
            name,
            Function::new(
                ctx.clone(),
                move |ctx: Ctx<'_>, kind: String, x: f64, z: f64, r: f64, m3: f64| -> rquickjs::Result<f64> {
                    try_world(&ctx, &b, |world, _| {
                        let Some(access) = world.get_resource::<FluidAccess>().copied() else {
                            return Err(throw(
                                &ctx,
                                "script.no_module: fluids need the fluid module and a FluidField".into(),
                            ));
                        };
                        let edit = if adding { access.add } else { access.remove };
                        edit(world, &kind, [x as f32, z as f32, r as f32], m3)
                            .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                    })
                },
            )?,
        )?;
    }
    // `engine.weather*` (decision 0424): offered by the weather module through
    // `WeatherAccess`, so scripts do not depend on it. Reads give nothing without `Weather`;
    // a paint throws.
    let b = Arc::clone(bridge);
    h.set(
        "weather_sample",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, x: f64, z: f64| -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, _| {
                    let access = world.get_resource::<WeatherAccess>().copied();
                    access
                        .and_then(|a| (a.sample)(world, x, z))
                        .map_or_else(Vec::new, |s| engine_core::weather::in_units(&s).to_vec())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "weather_read",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, quantity: String, rect: Vec<f64>| -> rquickjs::Result<Vec<f64>> {
                try_world(&ctx, &b, |world, _| {
                    let Some(access) = world.get_resource::<WeatherAccess>().copied() else {
                        return Ok(Vec::new());
                    };
                    let q = WeatherQuantity::parse(&quantity).ok_or_else(|| {
                        throw(
                            &ctx,
                            format!("script.bad_value: no weather quantity `{quantity}`"),
                        )
                    })?;
                    let [x, z, cell, nx, nz] = rect[..] else {
                        return Err(throw(
                            &ctx,
                            "script.bad_value: weatherRead needs x, z, cellM, nx, nz".into(),
                        ));
                    };
                    // Whole numbers checked in the prelude; the casts saturate.
                    let r = WeatherRect {
                        x: x as i64,
                        z: z as i64,
                        cell_m: cell as u32,
                        nx: nx as u32,
                        nz: nz as u32,
                    };
                    let mut out = Vec::new();
                    (access.read)(world, r, q, &mut out)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                    // Rain sums can pass 2^53 only on cells larger than a country: exact below.
                    Ok(out.into_iter().map(|v| v as f64).collect())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "weather_set",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, shape: f64, a: Vec<f64>, v: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let Some(access) = world.get_resource::<WeatherAccess>().copied() else {
                        return Err(throw(
                            &ctx,
                            "script.no_module: weather needs the weather module and a Weather resource"
                                .into(),
                        ));
                    };
                    let at = |i: usize| a.get(i).copied().unwrap_or(f64::NAN);
                    let area = match shape as u32 {
                        0 => WeatherArea::Circle {
                            x: at(0),
                            z: at(1),
                            radius: at(2),
                        },
                        1 => WeatherArea::Rect {
                            x0: at(0),
                            z0: at(1),
                            x1: at(2),
                            z1: at(3),
                        },
                        2 => WeatherArea::Line {
                            x0: at(0),
                            z0: at(1),
                            x1: at(2),
                            z1: at(3),
                            width: at(4),
                        },
                        _ => WeatherArea::All,
                    };
                    let mut given = [None; 6];
                    for (i, g) in given.iter_mut().enumerate() {
                        *g = v.get(i).copied().filter(|x| !x.is_nan());
                    }
                    let values = engine_core::weather::values_from_units(given)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                    (access.paint)(world, area, &values)
                        .map(|n| n as f64)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    // `engine.weatherWarmth` (WLD-22, decision 0801): warmth a game holds, through
    // `WarmthAccess`. Shape 4 is the shift, 0 to 3 an area as `weather_set`; world -1 is the
    // flat weather.
    let b = Arc::clone(bridge);
    h.set(
        "weather_warmth",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  shape: f64,
                  a: Vec<f64>,
                  c: f64,
                  on: f64,
                  face: f64|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let Some(access) = world.get_resource::<WarmthAccess>().copied() else {
                        return Err(throw(
                            &ctx,
                            "script.no_module: held warmth needs the weather module".into(),
                        ));
                    };
                    let limit = f64::from(engine_core::weather::MAX_HELD_C) / 100.0;
                    if !(c.is_finite() && c.abs() <= limit) {
                        return Err(throw(
                            &ctx,
                            format!("script.bad_value: weatherWarmth takes -{limit} to {limit} C"),
                        ));
                    }
                    let at = |i: usize| a.get(i).copied().unwrap_or(f64::NAN);
                    let area = match shape as u32 {
                        0 => WeatherArea::Circle {
                            x: at(0),
                            z: at(1),
                            radius: at(2),
                        },
                        1 => WeatherArea::Rect {
                            x0: at(0),
                            z0: at(1),
                            x1: at(2),
                            z1: at(3),
                        },
                        2 => WeatherArea::Line {
                            x0: at(0),
                            z0: at(1),
                            x1: at(2),
                            z1: at(3),
                            width: at(4),
                        },
                        _ => WeatherArea::All,
                    };
                    let place = if shape as u32 == 4 {
                        WarmthPlace::Shift
                    } else {
                        WarmthPlace::Field {
                            area,
                            face: face.max(0.0) as usize,
                        }
                    };
                    let on = (on >= 0.0).then_some(on as u64);
                    (access.set)(world, on, place, (c * 100.0).round() as i32)
                        .map(|n| n as f64)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    // `engine.crowd*` (decision 0492): offered by the crowd module through `CrowdAccess`, so
    // scripts do not depend on navigation. Edits throw without a crowd; reads give nothing.
    // A filter comes as [goal, kind, tag, x, y, z, radius]; -1 (radius: below 0) is "any".
    fn crowd_filter(f: &[f64]) -> CrowdFilter {
        let pick = |i: usize| f.get(i).copied().filter(|v| *v >= 0.0).map(|v| v as u32);
        let at = |i: usize| f.get(i).copied().unwrap_or(0.0) as f32;
        CrowdFilter {
            goal: pick(0),
            kind: pick(1),
            tag: pick(2),
            near: f
                .get(6)
                .copied()
                .filter(|r| *r >= 0.0)
                .map(|r| [at(3), at(4), at(5), r as f32]),
        }
    }
    fn crowd_access(ctx: &Ctx<'_>, world: &World) -> rquickjs::Result<CrowdAccess> {
        world.get_resource::<CrowdAccess>().copied().ok_or_else(|| {
            throw(
                ctx,
                "script.no_module: crowds need the navigation module and a Crowd".into(),
            )
        })
    }
    /// Points from a flat list of x, y, z; refused when it is not a multiple of three.
    fn flat_points(ctx: &Ctx<'_>, flat: &[f64]) -> rquickjs::Result<Vec<[f32; 3]>> {
        if !flat.len().is_multiple_of(3) {
            return Err(throw(ctx, "script.bad_value: points come as x, y, z each".into()));
        }
        Ok(flat
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| [p[0] as f32, p[1] as f32, p[2] as f32])
            .collect())
    }
    let b = Arc::clone(bridge);
    h.set(
        "crowd_add",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  crowd: f64,
                  at: Vec<f64>,
                  goal: f64,
                  kind: f64,
                  tag: f64|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = crowd_access(&ctx, world)?;
                    let p = |i: usize| at.get(i).copied().unwrap_or(0.0) as f32;
                    (a.add)(
                        world,
                        crowd as u64,
                        [p(0), p(1), p(2)],
                        goal as u32,
                        kind as u32,
                        tag as u32,
                    )
                    .map(f64::from)
                    .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_remove",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = crowd_access(&ctx, world)?;
                    (a.remove)(world, crowd as u64, row as u32)
                        .map(f64::from)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_goal",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, goal: f64, filter: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = crowd_access(&ctx, world)?;
                    (a.goal)(world, crowd as u64, crowd_filter(&filter), goal as u32)
                        .map(f64::from)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_goal_row",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64, goal: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = crowd_access(&ctx, world)?;
                    (a.goal_row)(world, crowd as u64, row as u32, goal as u32)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_send",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  crowd: f64,
                  row: f64,
                  kind: f64,
                  a: f64,
                  b2: f64,
                  c: f64|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let access = crowd_access(&ctx, world)?;
                    let target = match kind as u32 {
                        1 => CrowdTarget::Row(a as u32),
                        2 => CrowdTarget::Entity(a as u64),
                        _ => CrowdTarget::Point([a as f32, b2 as f32, c as f32]),
                    };
                    (access.send)(world, crowd as u64, row as u32, target)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    // Many rows in one call (decision 0827): a script call costs about 3.5 µs, so 500 rows
    // sent one by one cost 2 ms of script time a tick. Points come flat: x, y, z, x, y, z...
    let b = Arc::clone(bridge);
    h.set(
        "crowd_add_many",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  crowd: f64,
                  flat: Vec<f64>,
                  goal: f64,
                  kind: f64,
                  tag: f64|
                  -> rquickjs::Result<Vec<f64>> {
                try_world(&ctx, &b, |world, _| {
                    let access = crowd_access(&ctx, world)?;
                    let points = flat_points(&ctx, &flat)?;
                    (access.add_many)(world, crowd as u64, &points, goal as u32, kind as u32, tag as u32)
                        .map(|rows| rows.into_iter().map(f64::from).collect())
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_send_many",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, rows: Vec<f64>, flat: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let access = crowd_access(&ctx, world)?;
                    let points = flat_points(&ctx, &flat)?;
                    let rows: Vec<u32> = rows.iter().map(|&r| r as u32).collect();
                    let targets: Vec<CrowdTarget> = points.into_iter().map(CrowdTarget::Point).collect();
                    (access.send_many)(world, crowd as u64, &rows, &targets)
                        .map(f64::from)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_look",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64, v: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let access = crowd_access(&ctx, world)?;
                    // The prelude passes red, green, blue, strength, fade, patch, place, hide.
                    let at = |i: usize, d: f64| v.get(i).copied().unwrap_or(d);
                    let look = engine_core::module::CrowdRowLook {
                        second: [
                            at(0, 1.0) as f32,
                            at(1, 1.0) as f32,
                            at(2, 1.0) as f32,
                            at(3, 0.0) as f32,
                        ],
                        fade: at(4, 1.0) as f32,
                        patch: at(5, 0.0) as u32,
                        patch_place: at(6, 0.0) as u32,
                        hide: at(7, 0.0) as u32,
                    };
                    (access.look)(world, crowd as u64, row as u32, look)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_body",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64, body: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let access = crowd_access(&ctx, world)?;
                    (access.body)(world, crowd as u64, row as u32, body.max(0.0) as u32)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_pose",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64, clip: f64, yaw: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let access = crowd_access(&ctx, world)?;
                    // The prelude passes clip -1 for no pose; NaN is refused, not read as clip 0.
                    if !clip.is_finite() {
                        return Err(throw(&ctx, "script.bad_value: clip must be a number".into()));
                    }
                    let pose = (clip >= 0.0).then_some(engine_core::module::CrowdRowPose {
                        clip: clip as u32,
                        yaw_degrees: yaw as f32,
                    });
                    (access.pose)(world, crowd as u64, row as u32, pose)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    for (name, mid) in [("body_parts", false), ("body_mid_parts", true)] {
        let b = Arc::clone(bridge);
        h.set(
            name,
            Function::new(
                ctx.clone(),
                move |ctx: Ctx<'_>, index: f64, parts: Vec<f64>| -> rquickjs::Result<f64> {
                    try_world(&ctx, &b, |world, _| {
                        let mut bytes = Vec::with_capacity(parts.len());
                        for (i, &v) in parts.iter().enumerate() {
                            if !(0.0..=255.0).contains(&v) {
                                return Err(throw(
                                    &ctx,
                                    format!("script.bad_value: part {i} is {v}; a part is a byte, 0 to 255"),
                                ));
                            }
                            bytes.push(v.round() as u8);
                        }
                        let index = index.max(0.0) as u32;
                        let mut table =
                            world.get_resource_or_insert_with(engine_core::spatial::BodyTable::default);
                        let set = if mid {
                            table.set_mid_parts(index, &bytes)
                        } else {
                            table.set_parts(index, &bytes)
                        };
                        set.map(|()| 1.0)
                            .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                    })
                },
            )?,
        )?;
    }
    let b = Arc::clone(bridge);
    h.set(
        "body_set",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  index: f64,
                  channels: Vec<f64>,
                  stance: f64,
                  legs: Vec<f32>|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let body = body_of(&channels, stance)
                        .and_then(|mut b| b.set_legs(&legs).map(|()| b))
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                    world
                        .get_resource_or_insert_with(engine_core::spatial::BodyTable::default)
                        .set(index.max(0.0) as u32, body)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "body_pick",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  id: f64,
                  from: Vec<f32>,
                  way: Vec<f32>,
                  most: f32|
                  -> rquickjs::Result<Option<String>> {
                try_world(&ctx, &b, |world, br| {
                    let Some(&e) = br.ids.get(&(id as u64)) else {
                        return Err(throw(
                            &ctx,
                            format!("script.no_entity: entity {id} does not exist"),
                        ));
                    };
                    // It poses the parts it may meet: a few thousand vertices.
                    br.charge(Cost::CALL.saturating_mul(64));
                    let found = match (vec3_of(&from), vec3_of(&way)) {
                        (Some(f), Some(w)) => engine_anim::body_pick::body_part_at(world, e, f, w, most),
                        (Some(f), None) => engine_anim::body_pick::body_part_near(world, e, f, most),
                        _ => Err("a point has x, y and z".into()),
                    };
                    let found = found.map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                    Ok(found.map(|p| {
                        let v = |v: engine_core::spatial::Vec3| serde_json::json!({ "x": v.x, "y": v.y, "z": v.z });
                        serde_json::json!({
                            "place": p.place, "layer": p.layer, "byte": p.byte, "variant": p.variant,
                            "distance": p.distance, "point": v(p.point), "normal": v(p.normal),
                        })
                        .to_string()
                    }))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "body_ease",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64, places: Vec<String>, numbers: Vec<f32>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let parts = places.into_iter().zip(numbers.as_chunks::<6>().0.iter());
                    let parts = parts.map(|(place, n)| engine_core::spatial::EasedPart {
                        place,
                        layer: n[0].max(0.0) as u32,
                        lift: n[1],
                        shift: engine_core::spatial::Vec3::new(n[2], n[3], n[4]),
                        mark: n[5],
                    });
                    let parts = parts.collect();
                    world
                        .get_resource_or_insert_with(engine_core::spatial::EasedParts::default)
                        .set(id as u64, parts)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_near",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  crowd: f64,
                  rows: Vec<f64>,
                  radius: f64,
                  max: f64|
                  -> rquickjs::Result<Vec<Vec<f64>>> {
                try_world(&ctx, &b, |world, bridge| {
                    let access = crowd_access(&ctx, world)?;
                    // Each row asked and each row given back is engine work like a call.
                    bridge.charge(Cost::CALL.saturating_mul(rows.len() as u64 / 16));
                    let asked: Vec<u32> = rows.iter().map(|&r| r as u32).collect();
                    (access.near)(world, crowd as u64, &asked, radius as f32, max as u32)
                        .map(|lists| {
                            lists
                                .into_iter()
                                .map(|l| l.into_iter().map(f64::from).collect())
                                .collect()
                        })
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_pace",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64, pace: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = crowd_access(&ctx, world)?;
                    (a.pace)(world, crowd as u64, row as u32, pace as f32)
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_set_data",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64, tag: f64, data: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = crowd_access(&ctx, world)?;
                    let n = |i: usize| data.get(i).copied().unwrap_or(0.0) as f32;
                    (a.set_data)(world, crowd as u64, row as u32, tag as u32, [n(0), n(1)])
                        .map(|()| 1.0)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_count",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, filter: Vec<f64>| -> rquickjs::Result<f64> {
                in_world(&ctx, &b, |world, br| {
                    br.charge(Cost::QUERY);
                    let access = world.get_resource::<CrowdAccess>().copied();
                    access
                        .and_then(|a| (a.count)(world, crowd as u64, crowd_filter(&filter)).ok())
                        .map_or(0.0, |n| n as f64)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_row",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64| -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, _| {
                    let access = world.get_resource::<CrowdAccess>().copied();
                    let Some(v) = access.and_then(|a| (a.row)(world, crowd as u64, row as u32)) else {
                        return Vec::new();
                    };
                    // Status by its place in the prelude's list.
                    let status = ["free", "waiting", "moving", "arrived", "blocked", "out"]
                        .iter()
                        .position(|s| *s == v.status)
                        .unwrap_or(0);
                    let mut out: Vec<f64> = v
                        .position
                        .iter()
                        .chain(&v.velocity)
                        .map(|x| f64::from(*x))
                        .collect();
                    out.extend([
                        status as f64,
                        f64::from(v.goal),
                        f64::from(v.kind),
                        f64::from(v.tag),
                        f64::from(v.data[0]),
                        f64::from(v.data[1]),
                        f64::from(v.band),
                        f64::from(v.pace),
                    ]);
                    out
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_take",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, crowd: f64, row: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, br| {
                    let a = crowd_access(&ctx, world)?;
                    br.take_out(&ctx, world, |w| (a.take)(w, crowd as u64, row as u32))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "crowd_put",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, entity: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, br| {
                    let a = crowd_access(&ctx, world)?;
                    br.put_back(world, entity as u64, |w| (a.put)(w, entity as u64))
                        .map(f64::from)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    // `engine.scatter*` (package WLD-17, decision 0581): offered by the scatter module through
    // `ScatterAccess`. Edits throw without a scatter state; reads give nothing. A filter comes
    // as [item, stage, x, z, radius, cell from, cell to]; -1 (radius, cell to: below 0) is
    // "any". A row comes as 14 numbers: scatter, row, item, stage, age, a, b, x, y, z, turn,
    // scale, cell, distance.
    fn scatter_filter(f: &[f64]) -> ScatterFilter {
        let pick = |i: usize| f.get(i).copied().filter(|v| *v >= 0.0).map(|v| v as u32);
        let at = |i: usize| f.get(i).copied().unwrap_or(0.0) as f32;
        ScatterFilter {
            item: pick(0),
            stage: pick(1),
            near: f
                .get(4)
                .copied()
                .filter(|r| *r >= 0.0)
                .map(|r| [at(2), at(3), r as f32]),
            cells: f
                .get(6)
                .copied()
                .filter(|t| *t >= 0.0)
                .map(|t| [f.get(5).copied().unwrap_or(0.0).max(0.0) as u32, t as u32]),
        }
    }
    fn scatter_rows(rows: &[ScatterRowView]) -> Vec<f64> {
        let mut out = Vec::with_capacity(rows.len() * 14);
        for v in rows {
            out.extend([
                v.scatter as f64,
                v.row as f64,
                f64::from(v.item),
                f64::from(v.stage),
                f64::from(v.age),
                f64::from(v.data[0]),
                f64::from(v.data[1]),
                f64::from(v.position[0]),
                f64::from(v.position[1]),
                f64::from(v.position[2]),
                f64::from(v.turn_degrees),
                f64::from(v.scale),
                f64::from(v.cell),
                f64::from(v.distance),
            ]);
        }
        out
    }
    fn scatter_access(ctx: &Ctx<'_>, world: &World) -> rquickjs::Result<ScatterAccess> {
        world.get_resource::<ScatterAccess>().copied().ok_or_else(|| {
            throw(
                ctx,
                "script.no_module: scatter rows need the scatter module and a Scatter".into(),
            )
        })
    }
    let b = Arc::clone(bridge);
    h.set(
        "scatter_take",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, scatter: f64, row: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, br| {
                    let a = scatter_access(&ctx, world)?;
                    br.take_out(&ctx, world, |w| {
                        (a.take)(w, Some(&br.registry), scatter as u64, row as u64)
                    })
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_put",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, entity: f64| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, br| {
                    let a = scatter_access(&ctx, world)?;
                    br.put_back(world, entity as u64, |w| (a.put)(w, entity as u64))
                        .map(|r| r as f64)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_plant",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, scatter: f64, p: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = scatter_access(&ctx, world)?;
                    let n = |i: usize| p.get(i).copied().unwrap_or(0.0);
                    let plant = ScatterPlant {
                        item: n(0).max(0.0) as u32,
                        stage: n(1).max(0.0) as u32,
                        at: [n(2) as f32, n(3) as f32, n(4) as f32],
                        turn_degrees: n(5) as f32,
                        scale: p.get(6).copied().unwrap_or(1.0) as f32,
                    };
                    (a.plant)(world, scatter as u64, plant)
                        .map(|r| r as f64)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_set_stage",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  scatter: f64,
                  filter: Vec<f64>,
                  stage: f64,
                  limit: f64|
                  -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    let a = scatter_access(&ctx, world)?;
                    (a.set_stage)(
                        world,
                        scatter as u64,
                        scatter_filter(&filter),
                        stage.max(0.0) as u32,
                        limit.max(0.0) as u64,
                    )
                    .map(|n| n as f64)
                    .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_set_data",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, scatter: f64, row: f64, x: f64, y: f64| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, _| {
                    let a = scatter_access(&ctx, world)?;
                    (a.set_data)(world, scatter as u64, row as u64, [x as i32, y as i32])
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_count",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, scatter: f64, filter: Vec<f64>| -> rquickjs::Result<f64> {
                in_world(&ctx, &b, |world, br| {
                    br.charge(Cost::QUERY);
                    let access = world.get_resource::<ScatterAccess>().copied();
                    access
                        .and_then(|a| (a.count)(world, scatter as u64, scatter_filter(&filter)).ok())
                        .map_or(0.0, |n| n as f64)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_row",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, scatter: f64, row: f64| -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, _| {
                    let access = world.get_resource::<ScatterAccess>().copied();
                    let v = access.and_then(|a| (a.row)(world, scatter as u64, row as u64));
                    scatter_rows(v.as_slice())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_near",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  scatter: f64,
                  at: Vec<f64>,
                  limit: f64,
                  skip: f64|
                  -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, br| {
                    br.charge(Cost::QUERY);
                    let access = world.get_resource::<ScatterAccess>().copied();
                    let p = |i: usize| at.get(i).copied().unwrap_or(0.0) as f32;
                    let rows = access.map_or(Vec::new(), |a| {
                        (a.near)(
                            world,
                            scatter as u64,
                            [p(0), p(1), p(2)],
                            p(3),
                            limit.max(0.0) as usize,
                            skip.max(0.0) as usize,
                        )
                    });
                    scatter_rows(&rows)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "scatter_ray",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  scatter: f64,
                  origin: Vec<f64>,
                  dir: Vec<f64>,
                  max: f64|
                  -> rquickjs::Result<Vec<f64>> {
                in_world(&ctx, &b, |world, br| {
                    br.charge(Cost::QUERY);
                    let access = world.get_resource::<ScatterAccess>().copied();
                    let v3 = |v: &[f64]| [0, 1, 2].map(|i| v.get(i).copied().unwrap_or(0.0) as f32);
                    let hit = access
                        .and_then(|a| (a.ray)(world, scatter as u64, v3(&origin), v3(&dir), max as f32));
                    scatter_rows(hit.as_slice())
                })
            },
        )?,
    )?;
    // `engine.navPath` and `engine.navReachable` (decision 0488): offered by navigation through
    // `NavAccess`. Flat numbers: [] for null, else [complete, x, y, z, x, y, z, ...].
    let b = Arc::clone(bridge);
    h.set(
        "nav_path",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>,
                  surface: f64,
                  from: Vec<f64>,
                  to: Vec<f64>,
                  clearance: f64|
                  -> rquickjs::Result<Vec<f64>> {
                try_world(&ctx, &b, |world, br| {
                    br.charge(Cost::ROUTE);
                    let access = world.get_resource::<NavAccess>().copied().ok_or_else(|| {
                        throw(
                            &ctx,
                            "script.no_module: routes need the navigation module and a NavArea or NavSurface"
                                .into(),
                        )
                    })?;
                    let p = |v: &[f64]| {
                        let at = |i: usize| v.get(i).copied().unwrap_or(0.0) as f32;
                        [at(0), at(1), at(2)]
                    };
                    let route =
                        (access.path)(world, surface as u64, p(&from), p(&to), clearance.max(0.0) as f32)
                            .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                    Ok(route.map_or_else(Vec::new, |r| {
                        let mut out = Vec::with_capacity(1 + 3 * r.corners.len());
                        out.push(if r.complete { 1.0 } else { 0.0 });
                        out.extend(r.corners.iter().flatten().map(|v| f64::from(*v)));
                        out
                    }))
                })
            },
        )?,
    )?;
    // `engine.everySliced` and `engine.cancelSliced` (decision 0355): the cursor lives in core
    // (`SlowCursors`), keyed by the entity whose turn it is and the function's name.
    let b = Arc::clone(bridge);
    h.set(
        "slow_set",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, call: String, ticks: f64, count: f64| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    // Both are whole numbers >= 0 (checked in the prelude); the casts saturate.
                    engine_core::slow::set_script(world, br.current, &call, ticks as u64, count as u64)
                        .map_err(|e| throw(&ctx, e))
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "slow_cancel",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, call: String| {
            in_world(&ctx, &b, |world, br| {
                engine_core::slow::cancel_script(world, br.current, &call)
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "slow_begin",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>| {
            in_world(&ctx, &b, |_, br| {
                br.slow_started = Some(engine_host::time::Instant::now())
            })
        })?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "slow_end",
        Function::new(ctx.clone(), move |ctx: Ctx<'_>, call: String| {
            in_world(&ctx, &b, |world, br| {
                if let Some(started) = br.slow_started.take() {
                    let name = engine_core::slow::script_name(br.current, &call);
                    engine_core::slow::SlowStats::cost(world, &name, started);
                }
            })
        })?,
    )?;
    // `engine.groundHeight` and `engine.groundEdit` (decision 0430): offered by the ground
    // module (terrain) through `GroundAccess`, so scripts do not depend on it. Height is NaN
    // off the ground or without a ground module.
    let b = Arc::clone(bridge);
    h.set(
        "ground_height",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, x: f64, z: f64| -> rquickjs::Result<f64> {
                in_world(&ctx, &b, |world, _| {
                    let access = world.get_resource::<engine_core::ground::GroundAccess>().copied();
                    access
                        .and_then(|a| (a.height_at)(world, x, z))
                        .map_or(f64::NAN, |(h, _)| h)
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "ground_edit",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, mode: String, n: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode};
                    let Some(access) = world.get_resource::<GroundAccess>().copied() else {
                        return Err(throw(&ctx, "script.no_module: groundEdit needs the terrain module".into()));
                    };
                    let mode = match mode.as_str() {
                        "raise" => GroundEditMode::Raise,
                        "lower" => GroundEditMode::Lower,
                        "smooth" => GroundEditMode::Smooth,
                        "flatten" => GroundEditMode::Flatten,
                        "paint" => GroundEditMode::Paint,
                        other => {
                            return Err(throw(
                                &ctx,
                                format!("script.bad_value: groundEdit mode {other:?}; use raise, lower, smooth, flatten or paint"),
                            ));
                        }
                    };
                    // x, z, radius, amount, layer, height.
                    let v = |i: usize| n.get(i).copied().unwrap_or(0.0);
                    let edit = GroundEdit {
                        mode,
                        x: v(0),
                        z: v(1),
                        radius: v(2),
                        amount: v(3) as i64,
                        layer: v(4).max(0.0) as usize,
                        height: v(5) as i64,
                    };
                    (access.edit)(world, &edit)
                        .map(|n| n as f64)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: groundEdit: {m}")))
                })
            },
        )?,
    )?;
    // `engine.groundStore` and `engine.groundStoreEdit` (WLD-16, decision 0580): offered by the
    // terrain module through `GroundStoreAccess`. A read off the stores or without them is 0.
    let b = Arc::clone(bridge);
    h.set(
        "ground_store",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, store: String, x: f64, z: f64| -> rquickjs::Result<f64> {
                in_world(&ctx, &b, |world, _| {
                    use engine_core::ground::{GroundRead, GroundStoreAccess, to_mm};
                    let Some(access) = world.get_resource::<GroundStoreAccess>().copied() else {
                        return 0.0;
                    };
                    let read = GroundRead {
                        x_mm: to_mm(x),
                        z_mm: to_mm(z),
                        cell_mm: 1,
                        columns: 1,
                        rows: 1,
                    };
                    let mut out = [0u64];
                    (access.read)(world, &store, &read, &mut out);
                    out[0] as f64
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "ground_store_edit",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, mode: String, names: Vec<String>, n: Vec<f64>| -> rquickjs::Result<f64> {
                try_world(&ctx, &b, |world, _| {
                    use engine_core::ground::{GroundStoreAccess, StoreEdit, StoreEditMode};
                    let Some(access) = world.get_resource::<GroundStoreAccess>().copied() else {
                        return Err(throw(&ctx, "script.no_module: groundStoreEdit needs GroundStores".into()));
                    };
                    let mode = match mode.as_str() {
                        "give" => StoreEditMode::Give,
                        "take" => StoreEditMode::Take,
                        "move" => StoreEditMode::Move,
                        "soak" => StoreEditMode::Soak,
                        "spring" => StoreEditMode::Spring,
                        other => {
                            return Err(throw(
                                &ctx,
                                format!("script.bad_value: groundStoreEdit mode {other:?}; use give, take, move, soak or spring"),
                            ));
                        }
                    };
                    // store, to, kind; x, z, radius, amount.
                    let name = |i: usize| names.get(i).cloned().unwrap_or_default();
                    let v = |i: usize| n.get(i).copied().unwrap_or(0.0);
                    let edit = StoreEdit {
                        mode,
                        store: name(0),
                        to: name(1),
                        kind: name(2),
                        x: v(0),
                        z: v(1),
                        radius: v(2),
                        amount: v(3).max(0.0) as u64,
                    };
                    (access.edit)(world, &edit)
                        .map(|n| n as f64)
                        .map_err(|m| throw(&ctx, format!("script.bad_value: groundStoreEdit: {m}")))
                })
            },
        )?,
    )?;
    // `engine.setResource`: the registry checks the value as the `resource_set` operation
    // does; the new value is what later reads in this tick see.
    let b = Arc::clone(bridge);
    h.set(
        "set_resource",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, name: String, json: String| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    let entry = br
                        .registry
                        .get(&name)
                        .filter(|e| e.kind == Kind::Resource)
                        .ok_or_else(|| {
                            throw(
                                &ctx,
                                format!("script.unknown_resource: `{name}` is not a resource"),
                            )
                        })?;
                    let value: serde_json::Value = serde_json::from_str(&json)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))?;
                    let boxed = br.registry.from_json(entry, &value).map_err(|err| {
                        throw(
                            &ctx,
                            format!("script.bad_value: `{name}` does not accept {value}: {err}"),
                        )
                    })?;
                    entry
                        .insert(world, None, boxed)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))
                })
            },
        )?,
    )?;
    // `engine.playSound` and `engine.stopSound`: a request in the event log that the audio
    // module turns into a sound (decision 0498); the script crate does not know the audio
    // crate, only the event shapes. Checked here so a bad call throws at its own line.
    let b = Arc::clone(bridge);
    h.set(
        "play_sound",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, json: String| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    let req: serde_json::Value = serde_json::from_str(&json)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))?;
                    let bad = |m: &str| throw(&ctx, format!("script.bad_value: playSound {m}"));
                    if req["sound"].as_str().is_none_or(str::is_empty) {
                        return Err(bad("needs a sound name or file"));
                    }
                    for (key, max) in [("volume", f64::MAX), ("pitch", 8.0)] {
                        if let Some(v) = req.get(key).filter(|v| !v.is_null()) {
                            let v = v.as_f64().filter(|v| v.is_finite() && *v >= 0.0 && *v <= max);
                            if v.is_none() || (key == "pitch" && v == Some(0.0)) {
                                return Err(bad(&format!(
                                    "`{key}` must be a number above 0 and at most {max}"
                                )));
                            }
                        }
                    }
                    if let Some(at) = req.get("at").filter(|v| !v.is_null())
                        && !at.as_array().is_some_and(|a| {
                            a.len() == 3 && a.iter().all(|c| c.as_f64().is_some_and(f64::is_finite))
                        })
                    {
                        return Err(bad("`at` must be a point with finite x, y and z"));
                    }
                    if let Some(id) = req.get("entity").and_then(serde_json::Value::as_u64)
                        && !br.ids.contains_key(&id)
                    {
                        return Err(throw(
                            &ctx,
                            format!("script.no_entity: entity {id} does not exist"),
                        ));
                    }
                    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
                    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
                        log.push(tick, "sound_request", Some(br.current), None, req);
                    }
                    Ok(())
                })
            },
        )?,
    )?;
    // `engine.caption`: a caption with no sound, in the event log for the host to show
    // (decision 0687). Never simulation state: nothing reads it back.
    let b = Arc::clone(bridge);
    h.set(
        "caption",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, json: String| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    let req: serde_json::Value = serde_json::from_str(&json)
                        .map_err(|err| throw(&ctx, format!("script.bad_value: {err}")))?;
                    let bad = |m: &str| throw(&ctx, format!("script.bad_value: caption {m}"));
                    if req["key"].as_str().is_none_or(str::is_empty) {
                        return Err(bad("needs a text key"));
                    }
                    for (key, lo, hi) in [
                        ("importance", 0.0, 3.0),
                        ("seconds", 0.0, 30.0),
                        ("pan", -1.0, 1.0),
                    ] {
                        if let Some(v) = req.get(key).filter(|v| !v.is_null())
                            && !v.as_f64().is_some_and(|v| v.is_finite() && v >= lo && v <= hi)
                        {
                            return Err(bad(&format!("`{key}` must be a number from {lo} to {hi}")));
                        }
                    }
                    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
                    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
                        log.push(tick, "caption_request", Some(br.current), None, req);
                    }
                    Ok(())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "stop_sound",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64, fade: f64| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    if !br.ids.contains_key(&(id as u64)) {
                        return Err(throw(
                            &ctx,
                            format!("script.no_entity: entity {id} does not exist"),
                        ));
                    }
                    if !fade.is_finite() || fade < 0.0 {
                        return Err(throw(
                            &ctx,
                            "script.bad_value: stopSound fade must be seconds, 0 or more".into(),
                        ));
                    }
                    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
                    if let Some(mut log) = world.get_resource_mut::<EventLog>() {
                        log.push(
                            tick,
                            "sound_stop",
                            Some(br.current),
                            None,
                            serde_json::json!({ "entity": id as u64, "fade": fade }),
                        );
                    }
                    Ok(())
                })
            },
        )?,
    )?;
    // Shape and ray queries: text in, text out (a call is rare next to `get` and `set`).
    let b = Arc::clone(bridge);
    h.set(
        "overlap",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, json: String| -> rquickjs::Result<String> {
                try_world(&ctx, &b, |world, br| {
                    br.charge(Cost::QUERY);
                    let q = query_args(&ctx, &json)?;
                    let hook = world
                        .get_resource::<OverlapQuery>()
                        .copied()
                        .ok_or_else(|| throw(&ctx, NO_PHYSICS.into()))?;
                    let shape = q.shape(&ctx)?;
                    let ids = (hook.0)(world, shape, q.pose(), q.filter())
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                    Ok(serde_json::json!(ids).to_string())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "shape_cast",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, json: String| -> rquickjs::Result<String> {
                try_world(&ctx, &b, |world, br| {
                    br.charge(Cost::QUERY);
                    let q = query_args(&ctx, &json)?;
                    let hook = world
                        .get_resource::<ShapeCastQuery>()
                        .copied()
                        .ok_or_else(|| throw(&ctx, NO_PHYSICS.into()))?;
                    let shape = q.shape(&ctx)?;
                    let hit = (hook.0)(world, shape, q.pose(), q.direction(), q.max, q.filter())
                        .map_err(|m| throw(&ctx, format!("script.bad_value: {m}")))?;
                    Ok(serde_json::json!(hit.map(hit_json)).to_string())
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "ray_all",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, json: String| -> rquickjs::Result<String> {
                try_world(&ctx, &b, |world, br| {
                    br.charge(Cost::QUERY);
                    let q = query_args(&ctx, &json)?;
                    let hook = world
                        .get_resource::<RayAllQuery>()
                        .copied()
                        .ok_or_else(|| throw(&ctx, NO_PHYSICS.into()))?;
                    let hits = (hook.0)(world, q.origin(), q.direction(), q.max, q.filter());
                    let hits: Vec<_> = hits.into_iter().map(hit_json).collect();
                    Ok(serde_json::json!(hits).to_string())
                })
            },
        )?,
    )?;
    install_jobs(ctx, &h, bridge)?;
    g.set("__host", h)?;
    Ok(())
}

const NO_PHYSICS: &str =
    "script.no_physics: the scene has no physics to query (add the PhysicsSettings resource)";

/// The arguments of a shape or ray query, as the prelude packs them.
#[derive(serde::Deserialize)]
struct QueryArgs {
    #[serde(default)]
    shape: serde_json::Value,
    #[serde(default)]
    at: [f32; 3],
    #[serde(default = "upright")]
    rotation: [f32; 4],
    #[serde(default)]
    dir: [f32; 3],
    #[serde(default = "far")]
    max: f32,
    #[serde(default)]
    layers: u32,
    exclude: Option<u64>,
    #[serde(default)]
    skip_sensors: bool,
}

fn upright() -> [f32; 4] {
    [0.0, 0.0, 0.0, 1.0]
}

fn far() -> f32 {
    1000.0
}

fn query_args(ctx: &Ctx<'_>, json: &str) -> rquickjs::Result<QueryArgs> {
    let q: QueryArgs = serde_json::from_str(json)
        .map_err(|err| throw(ctx, format!("script.bad_value: query options: {err}")))?;
    let finite =
        q.at.iter()
            .chain(&q.rotation)
            .chain(&q.dir)
            .all(|v| v.is_finite())
            && q.max >= 0.0;
    if !finite {
        return Err(throw(
            ctx,
            "script.bad_value: query numbers must be finite and the distance >= 0".into(),
        ));
    }
    Ok(q)
}

impl QueryArgs {
    fn shape(&self, ctx: &Ctx<'_>) -> rquickjs::Result<QueryShape> {
        let bad = || {
            throw(
                ctx,
                format!(
                    "script.bad_value: shape {} is not one of {{Ball: {{radius}}}}, {{Cuboid: {{half_extents}}}}, {{Capsule: {{half_height, radius}}}}, {{Cylinder: {{half_height, radius}}}}",
                    self.shape
                ),
            )
        };
        let num = |v: &serde_json::Value, k: &str| v.get(k).and_then(|x| x.as_f64()).map(|x| x as f32);
        let obj = self.shape.as_object().filter(|o| o.len() == 1).ok_or_else(bad)?;
        let (kind, v) = obj.iter().next().ok_or_else(bad)?;
        let shape = match kind.as_str() {
            "Ball" => QueryShape::Ball {
                radius: num(v, "radius").ok_or_else(bad)?,
            },
            "Cuboid" => {
                let h = v.get("half_extents").and_then(|a| a.as_array()).ok_or_else(bad)?;
                let c = |i: usize| h.get(i).and_then(|x| x.as_f64()).map(|x| x as f32);
                QueryShape::Cuboid {
                    half_extents: [
                        c(0).ok_or_else(bad)?,
                        c(1).ok_or_else(bad)?,
                        c(2).ok_or_else(bad)?,
                    ],
                }
            }
            "Capsule" | "Cylinder" => {
                let (half_height, radius) = (
                    num(v, "half_height").ok_or_else(bad)?,
                    num(v, "radius").ok_or_else(bad)?,
                );
                if kind == "Capsule" {
                    QueryShape::Capsule { half_height, radius }
                } else {
                    QueryShape::Cylinder { half_height, radius }
                }
            }
            _ => return Err(bad()),
        };
        let sizes_ok = match shape {
            QueryShape::Ball { radius } => radius > 0.0,
            QueryShape::Cuboid { half_extents: h } => h.iter().all(|v| *v > 0.0),
            QueryShape::Capsule { half_height, radius } | QueryShape::Cylinder { half_height, radius } => {
                half_height >= 0.0 && radius > 0.0
            }
        };
        if sizes_ok {
            Ok(shape)
        } else {
            Err(throw(
                ctx,
                "script.bad_value: shape sizes must be positive".into(),
            ))
        }
    }
    fn pose(&self) -> Pose {
        Pose {
            position: self.at,
            rotation: self.rotation,
        }
    }
    fn origin(&self) -> [f32; 3] {
        self.at
    }
    fn direction(&self) -> [f32; 3] {
        self.dir
    }
    fn filter(&self) -> QueryFilter {
        QueryFilter {
            exclude: self.exclude,
            skip_sensors: self.skip_sensors,
            layers: self.layers,
        }
    }
}

fn hit_json(h: engine_core::module::RayHit) -> serde_json::Value {
    let p = |a: [f32; 3]| serde_json::json!({ "x": a[0], "y": a[1], "z": a[2] });
    let mut hit = serde_json::json!({
        "entity": h.entity,
        "distance": h.distance,
        "point": p(h.point),
        "normal": p(h.normal),
    });
    if let Some(t) = h.tile {
        // `entity` is the tile map (decision 0446).
        hit["tile"] = serde_json::json!({ "layer": t.layer, "x": t.x, "y": t.y });
    }
    hit
}

/// The entity a job function means: `-1` is the entity whose hook runs.
fn job_entity(ctx: &Ctx<'_>, br: &Bridge, id: f64) -> rquickjs::Result<Entity> {
    let id = if id < 0.0 { br.current } else { id as u64 };
    br.ids
        .get(&id)
        .copied()
        .ok_or_else(|| throw(ctx, format!("script.no_entity: entity {id} does not exist")))
}

/// A script's own typed array, copied for a job run.
enum OwnedArray<'js> {
    F32(TypedArray<'js, f32>, Vec<f32>),
    F64(TypedArray<'js, f64>, Vec<f64>),
    I32(TypedArray<'js, i32>, Vec<i32>),
}

fn copy_in<T: bytemuck::Pod>(ta: &TypedArray<'_, T>) -> Vec<T> {
    let Some(raw) = ta.as_raw() else {
        return Vec::new();
    };
    // SAFETY: C FFI read. The bytes belong to a live QuickJS typed array, and no JavaScript
    // runs while they are borrowed, so nothing can resize or free them. Reviewed and kept by
    // the owner (decision 0104): the safe per-element read measured 100 to 400 times slower.
    let bytes = unsafe { raw.as_ref() };
    let n = bytes.len() / std::mem::size_of::<T>();
    let mut v = vec![T::zeroed(); n];
    // A plain byte copy (memcpy); `bytemuck` checks the sizes, so no alignment or length
    // assumptions are taken on trust.
    let dst: &mut [u8] = bytemuck::cast_slice_mut(&mut v);
    let len = dst.len();
    dst.copy_from_slice(&bytes[..len]);
    v
}

fn copy_out<T: bytemuck::Pod>(ta: &TypedArray<'_, T>, v: &[T]) {
    let Some(mut raw) = ta.as_raw() else {
        return;
    };
    // SAFETY: C FFI write, as in `copy_in`; the run did not call into JavaScript, so the
    // buffer is unchanged in size.
    let bytes = unsafe { raw.as_mut() };
    let src: &[u8] = bytemuck::cast_slice(v);
    let n = src
        .len()
        .min(bytes.len() / std::mem::size_of::<T>() * std::mem::size_of::<T>());
    bytes[..n].copy_from_slice(&src[..n]);
}

/// One parsed `engine.jobs.run` argument.
enum JsJobArg<'js> {
    Data(Entity, String, JobArgMode),
    Array(OwnedArray<'js>, JobArgMode),
    Number(f64),
    Bool(bool),
    ChunkStart,
}

fn job_mode(ctx: &Ctx<'_>, mode: &str) -> rquickjs::Result<JobArgMode> {
    match mode {
        "write" => Ok(JobArgMode::Write),
        "read" => Ok(JobArgMode::Read),
        "whole" => Ok(JobArgMode::Whole),
        other => Err(throw(ctx, format!("jobts.args: unknown argument mode `{other}`"))),
    }
}

fn parse_job_args<'js>(
    ctx: &Ctx<'js>,
    br: &Bridge,
    args: &[Value<'js>],
) -> rquickjs::Result<Vec<JsJobArg<'js>>> {
    let mut out = Vec::with_capacity(args.len());
    for (i, v) in args.iter().enumerate() {
        if let Some(n) = v.as_number() {
            out.push(JsJobArg::Number(n));
            continue;
        }
        if let Some(b) = v.as_bool() {
            out.push(JsJobArg::Bool(b));
            continue;
        }
        let bad = || {
            throw(
                ctx,
                format!(
                    "jobts.args: argument {i} is not a number, boolean, job array name, typed array or engine.jobs argument"
                ),
            )
        };
        let Some(o) = v.as_object() else {
            return Err(bad());
        };
        let mode: String = o.get("mode").map_err(|_| bad())?;
        if mode == "chunk_start" {
            out.push(JsJobArg::ChunkStart);
            continue;
        }
        let mode = job_mode(ctx, &mode)?;
        let array: Value = o.get("array")?;
        if let Some(a) = array.as_object() {
            let owned = if let Some(t) = a.as_typed_array::<f32>() {
                OwnedArray::F32(t.clone(), copy_in(t))
            } else if let Some(t) = a.as_typed_array::<f64>() {
                OwnedArray::F64(t.clone(), copy_in(t))
            } else if let Some(t) = a.as_typed_array::<i32>() {
                OwnedArray::I32(t.clone(), copy_in(t))
            } else {
                return Err(throw(
                    ctx,
                    format!("jobts.args: argument {i} must be a Float32Array, Float64Array or Int32Array"),
                ));
            };
            out.push(JsJobArg::Array(owned, mode));
            continue;
        }
        let name: String = o.get("data").map_err(|_| bad())?;
        let entity: f64 = o.get("entity").unwrap_or(-1.0);
        out.push(JsJobArg::Data(job_entity(ctx, br, entity)?, name, mode));
    }
    Ok(out)
}

fn install_jobs<'js>(ctx: &Ctx<'js>, h: &Object<'js>, bridge: &Shared) -> rquickjs::Result<()> {
    let b = Arc::clone(bridge);
    h.set(
        "jobs_run",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, path: String, function: String, args: Vec<Value<'js>>, chunk: f64| -> rquickjs::Result<Vec<f64>> {
                try_world(&ctx, &b, |world, br| {
                    let Some(runner) = world.get_resource::<JobRunner>().copied() else {
                        return Err(throw(
                            &ctx,
                            "jobts.unavailable: this engine was built without job TypeScript (cargo feature `jobs-ts`)".into(),
                        ));
                    };
                    let mut parsed = parse_job_args(&ctx, br, &args)?;
                    let mut call_args: Vec<JobCallArg<'_>> = parsed
                        .iter_mut()
                        .map(|a| match a {
                            JsJobArg::Data(e, name, mode) => JobCallArg::Data {
                                entity: *e,
                                name: name.clone(),
                                mode: *mode,
                            },
                            JsJobArg::Array(OwnedArray::F32(_, v), mode) => JobCallArg::F32(v, *mode),
                            JsJobArg::Array(OwnedArray::F64(_, v), mode) => JobCallArg::F64(v, *mode),
                            JsJobArg::Array(OwnedArray::I32(_, v), mode) => JobCallArg::I32(v, *mode),
                            JsJobArg::Number(n) => JobCallArg::Number(*n),
                            JsJobArg::Bool(v) => JobCallArg::Bool(*v),
                            JsJobArg::ChunkStart => JobCallArg::ChunkStart,
                        })
                        .collect();
                    let call = JobCall {
                        path: &path,
                        function: &function,
                        chunk: chunk.max(0.0) as usize,
                    };
                    let result = (runner.0)(world, call, &mut call_args);
                    drop(call_args);
                    // Changed script arrays go back into their typed arrays (also after an
                    // error: chunks that finished keep their changes, like job arrays).
                    for a in &parsed {
                        match a {
                            JsJobArg::Array(OwnedArray::F32(t, v), JobArgMode::Write) => copy_out(t, v),
                            JsJobArg::Array(OwnedArray::F64(t, v), JobArgMode::Write) => copy_out(t, v),
                            JsJobArg::Array(OwnedArray::I32(t, v), JobArgMode::Write) => copy_out(t, v),
                            _ => {}
                        }
                    }
                    result.map_err(|d| {
                        let mut msg = format!("{}: {}", d.code, d.message);
                        if let Some(line) = d.line {
                            msg.push_str(&format!(" (line {line})"));
                        }
                        if let Some(fix) = d.fix {
                            msg.push_str(&format!("; fix: {fix}"));
                        }
                        throw(&ctx, msg)
                    })
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "jobs_get",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'js>, id: f64, name: String| -> rquickjs::Result<Value<'js>> {
                try_world(&ctx, &b, |world, br| {
                    let e = job_entity(&ctx, br, id)?;
                    let Some(values) = world.get::<JobData>(e).and_then(|d| d.get(&name)) else {
                        return Ok(Value::new_null(ctx.clone()));
                    };
                    Ok(match values {
                        JobValues::F32(v) => TypedArray::<f32>::new_copy(ctx.clone(), v)?.into_value(),
                        JobValues::F64(v) => TypedArray::<f64>::new_copy(ctx.clone(), v)?.into_value(),
                        JobValues::I32(v) => TypedArray::<i32>::new_copy(ctx.clone(), v)?.into_value(),
                    })
                })
            },
        )?,
    )?;
    let b = Arc::clone(bridge);
    h.set(
        "jobs_set",
        Function::new(
            ctx.clone(),
            move |ctx: Ctx<'_>, id: f64, name: String, values: Value<'_>| -> rquickjs::Result<()> {
                try_world(&ctx, &b, |world, br| {
                    let e = job_entity(&ctx, br, id)?;
                    let o = values.as_object();
                    let values = if let Some(t) = o.and_then(|o| o.as_typed_array::<f32>()) {
                        JobValues::F32(copy_in(t))
                    } else if let Some(t) = o.and_then(|o| o.as_typed_array::<f64>()) {
                        JobValues::F64(copy_in(t))
                    } else if let Some(t) = o.and_then(|o| o.as_typed_array::<i32>()) {
                        JobValues::I32(copy_in(t))
                    } else {
                        return Err(throw(
                            &ctx,
                            "script.bad_value: engine.jobs.set takes a Float32Array, Float64Array or Int32Array".into(),
                        ));
                    };
                    match world.get_mut::<JobData>(e) {
                        Some(mut d) => d.set(&name, values),
                        None => {
                            let mut d = JobData::default();
                            d.set(&name, values);
                            world.entity_mut(e).insert(d);
                        }
                    }
                    Ok(())
                })
            },
        )?,
    )?;
    Ok(())
}

/// Components a clone does not copy from its source.
const NOT_CLONED: [&str; 5] = [
    "ScriptState",
    "ScriptInit",
    "ScriptTimers",
    "ScriptInbox",
    "DestroyAt",
];

/// The next unused scene id; ids are never reused (see [`SpawnIds`]).
fn next_id(world: &mut World, ids: &BTreeMap<u64, Entity>) -> u64 {
    let max_live = ids.keys().next_back().copied().unwrap_or(0);
    engine_core::copy::take_ids(world, 1, max_live)
}

/// Spawns a scene entity now, after checking every component value first (nothing is
/// spawned if one is wrong). Its script, if any, starts on the next tick.
fn spawn(
    ctx: &Ctx<'_>,
    world: &mut World,
    br: &mut Bridge,
    comps: serde_json::Map<String, serde_json::Value>,
    name: Option<String>,
    state: Option<String>,
) -> rquickjs::Result<u64> {
    br.room(ctx)?;
    let mut values = Vec::new();
    // Declared components (decision 0366) go in after the registered ones, so a clone's copied
    // store takes the overrides.
    let mut parts = Vec::new();
    for (k, v) in &comps {
        if let Some(part) = game::read(world, k, v) {
            parts.push(part.map_err(|msg| throw(ctx, msg))?);
            continue;
        }
        let entry = component(ctx, &br.registry, k)?;
        let boxed = br
            .registry
            .from_json(entry, v)
            .map_err(|err| throw(ctx, format!("script.bad_value: `{k}` does not accept {v}: {err}")))?;
        values.push((entry, boxed));
    }
    let text: usize = comps.values().map(text_len).sum();
    let named = name.as_ref().map_or(0, String::len) + state.as_ref().map_or(0, String::len);
    br.charge(Cost::ENTITY + (text + named) as u64 / Cost::TEXT);
    let id = next_id(world, &br.ids);
    let mut ent = world.spawn(SceneId(id));
    if let Some(n) = &name {
        ent.insert(SceneName(n.clone()));
    }
    let e = ent.id();
    if let Some(data) = state {
        ent.insert(ScriptInit { data });
    }
    for (entry, boxed) in values {
        entry
            .insert(world, Some(e), boxed)
            .map_err(|err| throw(ctx, format!("script.bad_value: {err}")))?;
    }
    for part in parts {
        game::put(world, e, part).map_err(|msg| throw(ctx, msg))?;
    }
    br.ids.insert(id, e);
    if let Some(n) = name {
        br.names.entry(n).or_insert(id);
    }
    Ok(id)
}

/// `engine.spawnPrefab`: a copy of a prefab named in the scene's `PrefabSet` (decision 0346).
/// `at` is a `Transform` or `null`; `overrides` an object of components for the root. Returns
/// the root's id; the copy's other entities follow it in id order.
#[allow(clippy::too_many_arguments)]
fn spawn_prefab(
    ctx: &Ctx<'_>,
    world: &mut World,
    br: &mut Bridge,
    file: &str,
    at: &str,
    overrides: &str,
    name: Option<String>,
    state: Option<String>,
) -> rquickjs::Result<u64> {
    br.room(ctx)?;
    let text = overrides.len() + name.as_ref().map_or(0, String::len) + state.as_ref().map_or(0, String::len);
    br.charge(text as u64 / Cost::TEXT);
    let bad = |err: String| throw(ctx, format!("script.bad_value: {err}"));
    let at: serde_json::Value = serde_json::from_str(at).map_err(|e| bad(e.to_string()))?;
    let at = match at {
        serde_json::Value::Null => None,
        v => {
            let entry = component(ctx, &br.registry, "Transform")?;
            let boxed = br
                .registry
                .from_json(entry, &v)
                .map_err(|e| bad(format!("`at` is not a Transform: {e}")))?;
            let t = engine_core::spatial::Transform::from_reflect(boxed.as_partial_reflect())
                .ok_or_else(|| bad("`at` is not a Transform".into()))?;
            Some(t)
        }
    };
    let overrides: serde_json::Value = serde_json::from_str(overrides).map_err(|e| bad(e.to_string()))?;
    let serde_json::Value::Object(overrides) = overrides else {
        return Err(bad("spawnPrefab overrides must be an object of components".into()));
    };
    let max_live = br.ids.keys().next_back().copied().unwrap_or(0);
    let req = engine_core::prefab::SpawnRequest {
        file,
        at,
        overrides: Some(&overrides),
        name: name.as_deref(),
    };
    let placed = engine_core::prefab::spawn(world, &br.registry, &req, max_live).map_err(|e| {
        throw(
            ctx,
            e.0.first()
                .map_or_else(String::new, |d| format!("{}: {}", d.code, d.message)),
        )
    })?;
    let Some(&(root, root_entity)) = placed.first() else {
        return Err(bad(format!("prefab `{file}` has no entities")));
    };
    if let Some(data) = state {
        world.entity_mut(root_entity).insert(ScriptInit { data });
    }
    br.charge(Cost::ENTITY * placed.len() as u64);
    for (id, e) in placed {
        br.ids.insert(id, e);
        if let Some(n) = world.get::<SceneName>(e) {
            br.names.entry(n.0.clone()).or_insert(id);
        }
    }
    Ok(root)
}

fn action<R: Default>(
    ctx: &Ctx<'_>,
    bridge: &Shared,
    name: &str,
    f: impl FnOnce(&ActionState, &str) -> R,
) -> rquickjs::Result<R> {
    in_world(ctx, bridge, |w, _| {
        w.get_resource::<ActionState>()
            .map(|a| f(a, name))
            .unwrap_or_default()
    })
}

/// Bytes of string in a JSON value: the part of a component whose size a script chooses.
fn text_len(v: &serde_json::Value) -> usize {
    match v {
        serde_json::Value::String(s) => s.len(),
        serde_json::Value::Array(a) => a.iter().map(text_len).sum(),
        serde_json::Value::Object(o) => o.iter().map(|(k, v)| k.len() + text_len(v)).sum(),
        _ => 0,
    }
}

/// Logs an event; `text` is the length of its detail as text.
fn event(
    ctx: &Ctx<'_>,
    bridge: &Shared,
    kind: &str,
    text: usize,
    detail: serde_json::Value,
) -> rquickjs::Result<()> {
    in_world(ctx, bridge, |w, br| {
        br.charge(text as u64 / Cost::TEXT);
        let tick = w.get_resource::<SimClock>().map_or(0, |c| c.tick);
        if let Some(mut log) = w.get_resource_mut::<EventLog>() {
            log.push(tick, kind, Some(br.current), None, detail);
        }
    })
}

/// Records one `engine.debug.*` shape (`kind`: line, box, sphere, text; `json`: its numbers).
/// Bad input is ignored: a debug call must never throw or change the simulation.
fn debug_shape(world: &mut World, kind: &str, json: &str) {
    use engine_core::debug::{DebugShape, DebugShapes, MAX_TEXT, Shape, colors};
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let Some(mut shapes) = world.get_resource_mut::<DebugShapes>() else {
        return;
    };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(json) else {
        return;
    };
    let vec3 = |k: &str| -> Option<[f32; 3]> {
        let a = v.get(k)?.as_array()?;
        let n = |i: usize| {
            a.get(i)
                .and_then(serde_json::Value::as_f64)
                .filter(|x| x.is_finite())
        };
        Some([n(0)? as f32, n(1)? as f32, n(2)? as f32])
    };
    let num = |k: &str| {
        v.get(k)
            .and_then(serde_json::Value::as_f64)
            .filter(|x| x.is_finite())
            .map(|x| x as f32)
    };
    let color = v
        .get("color")
        .and_then(serde_json::Value::as_array)
        .and_then(|a| {
            let n = |i: usize, d: f64| {
                a.get(i)
                    .and_then(serde_json::Value::as_f64)
                    .filter(|x| x.is_finite())
                    .unwrap_or(d) as f32
            };
            (a.len() >= 3).then(|| [n(0, 1.0), n(1, 1.0), n(2, 1.0), n(3, 1.0)])
        })
        .unwrap_or(colors::WHITE);
    let frames = v
        .get("frames")
        .and_then(serde_json::Value::as_f64)
        .map_or(1, |f| f.max(1.0) as u64);
    let shape = match kind {
        "line" => match (vec3("a"), vec3("b")) {
            (Some(a), Some(b)) => Shape::Line { a, b },
            _ => return,
        },
        "box" => match (vec3("center"), vec3("half")) {
            (Some(center), Some(half)) => Shape::Box {
                center,
                half,
                rot: [0.0, 0.0, 0.0, 1.0],
            },
            _ => return,
        },
        "sphere" => match (vec3("center"), num("radius")) {
            (Some(center), Some(radius)) => Shape::Sphere { center, radius },
            _ => return,
        },
        "text" => match (vec3("at"), v.get("text").and_then(serde_json::Value::as_str)) {
            (Some(at), Some(t)) => Shape::Text {
                at,
                text: t.chars().take(MAX_TEXT).collect(),
            },
            _ => return,
        },
        _ => return,
    };
    shapes.push(tick, frames, DebugShape { shape, color });
}

fn component<'r>(
    ctx: &Ctx<'_>,
    registry: &'r Registry,
    name: &str,
) -> rquickjs::Result<&'r engine_core::registry::TypeEntry> {
    registry
        .get(name)
        .filter(|e| e.kind == Kind::Component)
        .ok_or_else(|| {
            throw(
                ctx,
                format!("script.unknown_component: `{name}` is not a component"),
            )
        })
}

/// `Math.pow` with the special cases JavaScript defines and C's `pow` does not.
fn js_pow(x: f64, y: f64) -> f64 {
    if y.is_nan() || ((x == 1.0 || x == -1.0) && y.is_infinite()) {
        return f64::NAN;
    }
    libm::pow(x, y)
}

/// Contacts of one entity from the previous tick, other entity ids in event order, and the
/// clip events its animation fired then (JSON text of a list, for `onAnimEvent`).
#[derive(Default, Clone)]
struct Contacts {
    collision_enter: Vec<f64>,
    collision_exit: Vec<f64>,
    trigger_enter: Vec<f64>,
    trigger_exit: Vec<f64>,
    anim_events: Option<String>,
}

impl<'js> rquickjs::IntoJs<'js> for Contacts {
    fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        let o = Object::new(ctx.clone())?;
        o.set("collisionEnter", self.collision_enter)?;
        o.set("collisionExit", self.collision_exit)?;
        o.set("triggerEnter", self.trigger_enter)?;
        o.set("triggerExit", self.trigger_exit)?;
        if let Some(text) = self.anim_events {
            o.set("animEvents", text)?;
        }
        Ok(o.into_value())
    }
}

/// The previous game tick: the one before, unless ticks were paused since (decision 0340).
/// While paused nothing is delivered: no turn would take it.
fn previous_tick(world: &World, tick: u64) -> Option<u64> {
    match world.get_resource::<engine_core::time::TickPause>() {
        Some(p) if p.paused => None,
        Some(p) => p.last_run.or(tick.checked_sub(1)),
        None => tick.checked_sub(1),
    }
}

fn contacts(
    world: &World,
    ids: &BTreeMap<u64, Entity>,
    registry: &Registry,
    tick: u64,
) -> BTreeMap<u64, Contacts> {
    let mut out: BTreeMap<u64, Contacts> = BTreeMap::new();
    let Some(previous) = previous_tick(world, tick) else {
        return out;
    };
    let mut events = Vec::new();
    // Through the snapshot's carry after a restore (decision 0886).
    for ev in listen::events_of(world, previous) {
        let enter = match ev.kind.as_str() {
            "collision_started" => true,
            "collision_stopped" => false,
            _ => continue,
        };
        if let (Some(a), Some(b)) = (ev.entity, ev.other) {
            events.push((enter, a, b));
        }
    }
    let sensor = |id: u64| -> bool {
        let (Some(entry), Some(&e)) = (registry.get("Collider"), ids.get(&id)) else {
            return false;
        };
        entry.get(world, Some(e)).is_some_and(|v| {
            registry.to_json(v.as_partial_reflect())["sensor"] == serde_json::Value::Bool(true)
        })
    };
    for (enter, a, b) in events {
        let trigger = sensor(a) || sensor(b);
        for (me, other) in [(a, b), (b, a)] {
            let c = out.entry(me).or_default();
            let list = match (trigger, enter) {
                (false, true) => &mut c.collision_enter,
                (false, false) => &mut c.collision_exit,
                (true, true) => &mut c.trigger_enter,
                (true, false) => &mut c.trigger_exit,
            };
            list.push(other as f64);
        }
    }
    out
}

/// Clip events (decision 0454) the animation step of the previous game tick wrote, added to
/// the deliveries for `onAnimEvent`: to the animated entity's script, or to its parent's
/// when the model has none (a model under a character capsule). They are read from the
/// `AnimEvents` component, not the event log, so a save made in between still delivers them.
fn anim_mail(world: &mut World, tick: u64, out: &mut BTreeMap<u64, Contacts>) {
    let Some(previous) = previous_tick(world, tick) else {
        return;
    };
    // A scene without clip events returns before building the query: a query state allocates
    // each time it is made, and this runs every tick (allocation budget, decision 0363).
    let any = world
        .components()
        .component_id::<engine_anim::AnimEvents>()
        .is_some_and(|id| world.archetypes().iter().any(|a| !a.is_empty() && a.contains(id)));
    if !any {
        return;
    }
    let mut q = world.query::<(&SceneId, &engine_anim::AnimEvents, Has<Script>, Option<&ChildOf>)>();
    let mut mail: BTreeMap<u64, Vec<serde_json::Value>> = BTreeMap::new();
    let mut want_parent = false;
    // By source id, so a parent hears its children in the same order after a load.
    let mut found: Vec<(u64, u64, &engine_anim::AnimEvents)> = Vec::new();
    for (id, fired, scripted, parent) in q.iter(world) {
        if fired.tick != previous || fired.events.is_empty() {
            continue;
        }
        let to = match (scripted, parent) {
            (true, _) => id.0,
            (false, Some(p)) => {
                want_parent = true;
                p.parent.0
            }
            (false, None) => continue,
        };
        found.push((id.0, to, fired));
    }
    found.sort_by_key(|f| f.0);
    for (from, to, fired) in found {
        mail.entry(to).or_default().extend(fired.events.iter().map(|e| {
            serde_json::json!({
                "entity": from, "name": e.name, "clip": e.clip, "time": e.time, "weight": e.weight
            })
        }));
    }
    if mail.is_empty() {
        return;
    }
    if want_parent {
        // Only scripted parents take mail.
        let mut s = world.query_filtered::<&SceneId, With<Script>>();
        let scripted: BTreeSet<u64> = s.iter(world).map(|id| id.0).collect();
        mail.retain(|id, _| scripted.contains(id));
    }
    for (id, list) in mail {
        out.entry(id).or_default().anim_events = Some(serde_json::Value::Array(list).to_string());
    }
}

/// What one script call returned: state text, timers text and the error text, each only
/// when there is something to save (the state or timers differ from what the entity held
/// before the call, or the call threw). A turn with nothing to save returns nothing at all.
struct Outcome {
    state: Option<String>,
    timers: Option<String>,
    error: Option<String>,
}

fn outcome(r: Result<Option<rquickjs::Array<'_>>, String>) -> Outcome {
    match r {
        Ok(None) => Outcome {
            state: None,
            timers: None,
            error: None,
        },
        Ok(Some(a)) => Outcome {
            state: a.get(0).ok().flatten(),
            timers: a.get(1).ok().flatten(),
            error: a.get(2).ok().flatten(),
        },
        Err(err) => Outcome {
            state: None,
            timers: None,
            error: Some(err),
        },
    }
}

/// A `script_error` event: the script, the error text with TypeScript positions, and where it
/// points (file, line, column of the innermost frame in a project file) and which entity
/// (id, name) it ran for. An entity whose turn fails again with the same text is not logged
/// again: its first event's `count` and `last_tick` change instead, while the event log
/// still holds it, so a script that fails every tick costs one event (MEMORY-AND-CRASHES.md,
/// bounded logs).
fn script_error(
    world: &mut World,
    stage: &mut cost::Stage,
    store: &imports::SharedStore,
    tick: u64,
    id: Option<u64>,
    path: &str,
    message: &str,
) {
    let store = imports::lock(store);
    let message = store.remap(message);
    if let Some(id) = id
        && let Some(r) = stage.repeats.get_mut(&id)
        && r.message == message
        && let Some(mut log) = world.get_resource_mut::<EventLog>()
        && let Some(held) = r.event.checked_sub(log.dropped)
        && let Some(ev) = log.events.get_mut(held as usize)
    {
        r.count += 1;
        ev.detail["count"] = r.count.into();
        ev.detail["last_tick"] = tick.into();
        return;
    }
    let mut detail = serde_json::json!({ "script": path, "message": message, "count": 1, "last_tick": tick });
    if let Some(name) = id
        .and_then(|id| stage.index.ids.get(&id))
        .and_then(|&e| world.get::<SceneName>(e))
    {
        detail["name"] = name.0.as_str().into();
    }
    if let Some((file, line, column)) = store.origin(&message) {
        detail["file"] = file.into();
        detail["line"] = line.into();
        detail["column"] = column.into();
    }
    drop(store);
    let mut log = world.resource_mut::<EventLog>();
    let event = log.end();
    log.push(tick, "script_error", id, None, detail);
    if let Some(id) = id {
        stage.repeats.insert(
            id,
            cost::Repeat {
                message,
                event,
                count: 1,
            },
        );
    }
}

/// The `Stage::Script` system: calls every script's hooks for its entities, by id; then
/// removes entities marked with [`DestroyAt`] (after their `onDestroy`); then loads scripts
/// that spawned entities use for the first time.
fn run_scripts(world: &mut World) {
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    let mut host = world.remove_resource::<ScriptHost>();
    if let Some(host) = &mut host {
        // Switches made between ticks and at the tick's start (decision 0343).
        switch::hooks(world, host, tick);
        turns(world, host, tick);
    }
    // A restored snapshot's heard events served this tick (decision 0367).
    world.remove_resource::<listen::HeardCarry>();
    destroy_marked(world, host.as_mut(), tick, engine_core::time::game_tick(world));
    if let Some(mut host) = host.take() {
        host.load_new(world, tick);
        world.insert_resource(host);
    }
}

/// The prelude's module name: the name `ctx.eval` gave it when it ran as a script, so the
/// file name in error stacks is the same. `imports::load` refuses a game script of this name.
pub(crate) const PRELUDE_NAME: &str = "eval_script";

/// The prelude as QuickJS bytecode, compiled once per process. Every script host used to
/// compile its 845 lines again, 3.4 ms of the 8 ms budget for restoring a rollback
/// checkpoint (each restore builds a new host); reading the bytecode takes a fraction.
#[cfg(not(target_arch = "wasm32"))]
fn prelude_code() -> engine_core::Result<&'static [u8]> {
    static CODE: OnceLock<Vec<u8>> = OnceLock::new();
    if let Some(code) = CODE.get() {
        return Ok(code);
    }
    // Compiled in a runtime of its own, so no host ever holds a second module of this name.
    let rt = Runtime::new().map_err(engine_error)?;
    let ctx = Context::full(&rt).map_err(engine_error)?;
    let code = ctx.with(|ctx| {
        JsModule::declare(ctx.clone(), PRELUDE_NAME, include_str!("prelude.js"))
            .and_then(|m| m.write(rquickjs::WriteOptions::default()))
            .map_err(|e| engine_error(exception_text(&ctx, e)))
    })?;
    // Two threads may compile at once; both compiled the same text, and the first one kept.
    Ok(CODE.get_or_init(|| code))
}

/// Runs the prelude in `ctx` from [`prelude_code`]. The prelude is one strict-mode function
/// call that sets globals, so it does the same as a module as it did as a script.
fn run_prelude(ctx: &Ctx<'_>) -> engine_core::Result<()> {
    // The page build (WebAssembly) compiles the prelude in the host itself, as before: a second
    // runtime for the one-time compile ran out of the page's call stack ("Maximum call stack
    // size exceeded", seen in the web test of this change), and a page never restores a
    // rollback checkpoint tick after tick, which is what the bytecode is for.
    #[cfg(target_arch = "wasm32")]
    {
        ctx.eval::<(), _>(include_str!("prelude.js"))
            .map_err(|e| engine_error(exception_text(ctx, e)))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        run_prelude_code(ctx)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn run_prelude_code(ctx: &Ctx<'_>) -> engine_core::Result<()> {
    let code = prelude_code()?;
    // SAFETY: `Module::load` hands `code` to QuickJS's `JS_ReadObject`, which does not check
    // bytecode: it must be valid for this exact QuickJS build (its `BC_VERSION` and opcode
    // set). It is: `code` is only ever the output of `Module::write` in `prelude_code` above,
    // in this process and so this build, never bytes from a file, a cache or a script.
    // (`JS_ReadObject` copies what it keeps; this build ignores the ROM-data flag rquickjs
    // passes, so the bytes need not outlive the runtime, though the `static` does anyway.)
    let module =
        unsafe { JsModule::load(ctx.clone(), code) }.map_err(|e| engine_error(exception_text(ctx, e)))?;
    let (_, done) = module.eval().map_err(|e| engine_error(exception_text(ctx, e)))?;
    done.finish::<()>()
        .map_err(|e| engine_error(exception_text(ctx, e)))
}

/// The parts of a host that lending the world needs.
struct Lender<'h> {
    spare: &'h Mutex<Option<World>>,
    bridge: &'h Shared,
    registry: &'h Arc<Registry>,
    fuel: &'h Arc<AtomicU64>,
}

impl Lender<'_> {
    /// Moves the world into the bridge for script calls, leaving the host's spare empty
    /// world in its place, and the id and name maps with it (moves of the structs, no
    /// allocation).
    fn lend(&self, world: &mut World, index: &mut cost::Index) {
        // Made once, on the first tick; afterwards the same empty world goes back and forth.
        let spare = self
            .spare
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .unwrap_or_default();
        *bridge_lock(self.bridge) = Some(Lent {
            world: std::mem::replace(world, spare),
            bridge: Bridge {
                fuel: Arc::clone(self.fuel),
                registry: Arc::clone(self.registry),
                ids: std::mem::take(&mut index.ids),
                names: std::mem::take(&mut index.names),
                current: 0,
                slow_started: None,
            },
        });
    }

    /// Moves the world back out of the bridge after script calls, and the maps with it (they
    /// now hold the entities spawned meanwhile, so the next tick's check finds them current).
    fn take_back(&self, world: &mut World, index: &mut cost::Index) {
        if let Some(lent) = bridge_lock(self.bridge).take() {
            let spare = std::mem::replace(world, lent.world);
            *self.spare.lock().unwrap_or_else(|p| p.into_inner()) = Some(spare);
            index.ids = lent.bridge.ids;
            index.names = lent.bridge.names;
        }
    }

    /// Tells engine calls which entity's turn it is. False when the entity is gone: an earlier
    /// turn of this tick put it back into its crowd or scatter.
    fn current(&self, id: u64) -> bool {
        bridge_lock(self.bridge).as_mut().is_some_and(|lent| {
            lent.bridge.current = id;
            lent.bridge.ids.contains_key(&id)
        })
    }
}

/// One entity's turn this tick. The texts it starts from are made into script strings
/// before the world is lent, so no Rust copy of them is needed; they are what the entity
/// held at the start of the stage, as before.
struct Turn<'h, 'js> {
    /// Position in the query, which orders repeated ids as before.
    pos: usize,
    id: u64,
    entity: Entity,
    /// The script, borrowed from the host's list of loaded scripts.
    path: &'h str,
    state: Option<rquickjs::String<'js>>,
    timers: Option<rquickjs::String<'js>>,
    init: Option<rquickjs::String<'js>>,
    /// This tick's slices of its slow systems, `[function, from, to]` each (decision 0355).
    slow: Option<rquickjs::Array<'js>>,
    /// Events of the previous tick it listens to, as a JSON list (decision 0367).
    heard: Option<rquickjs::String<'js>>,
    out: Option<Outcome>,
}

fn js_text<'js>(ctx: &Ctx<'js>, text: Option<&str>) -> Option<rquickjs::String<'js>> {
    text.and_then(|t| rquickjs::String::from_str(ctx.clone(), t).ok())
}

/// Wall time since `started` in whole nanoseconds.
fn nanos_since(started: engine_host::time::Instant) -> u64 {
    u64::try_from(started.elapsed().as_nanos()).unwrap_or(u64::MAX)
}

/// Gives each turn this tick's slices of its entity's slow systems (decision 0355), planned by
/// core before the script stage. Nothing is built when no script slow system is due.
fn slow_slices<'js>(ctx: &Ctx<'js>, world: &World, work: &mut [Turn<'_, 'js>]) {
    use engine_core::slow::{SlowCursors, SlowPlan};
    let (Some(plan), Some(cursors)) = (
        world.get_resource::<SlowPlan>(),
        world.get_resource::<SlowCursors>(),
    ) else {
        return;
    };
    let tick = world.get_resource::<SimClock>().map_or(0, |c| c.tick);
    if plan.tick != tick || !plan.slices.iter().any(|s| s.entity != 0) {
        return;
    }
    for t in work.iter_mut() {
        let mut list: Option<rquickjs::Array<'js>> = None;
        for s in plan.for_entity(t.id) {
            let Some(c) = cursors.list.get(s.cursor) else {
                continue;
            };
            let Ok(item) = rquickjs::Array::new(ctx.clone()) else {
                continue;
            };
            let filled = item.set(0, c.call.as_str()).is_ok()
                && item.set(1, s.from as f64).is_ok()
                && item.set(2, s.to as f64).is_ok();
            if !filled {
                continue;
            }
            if list.is_none() {
                list = rquickjs::Array::new(ctx.clone()).ok();
            }
            if let Some(l) = &list {
                let _ = l.set(l.len(), item);
            }
        }
        t.slow = list;
    }
}

fn turns(world: &mut World, host: &mut ScriptHost, tick: u64) {
    let ScriptHost {
        scripts,
        bridge,
        spare,
        registry,
        fuel,
        store,
        stage,
        ctx,
        ..
    } = host;
    let lender = Lender {
        spare,
        bridge,
        registry,
        fuel,
    };
    stage.index.refresh(world);
    // Physics runs after scripts, so contacts reported last tick are delivered now. A
    // contact involving a sensor collider goes to the trigger hooks instead (Unity's split).
    let mut contacts = contacts(world, &stage.index.ids, registry, tick);
    anim_mail(world, tick, &mut contacts);
    hand_mail::deliver(world, previous_tick(world, tick));
    let paused = engine_core::time::paused_now(world);
    let stuck = Cell::new(false);
    ctx.with(|ctx| {
        // Both exist from `build` on; scripts cannot run without them.
        let (Ok(run), Ok(modules), Ok(empty)) = (
            ctx.globals().get::<_, Function>("__run"),
            ctx.globals().get::<_, Object>(MODULES),
            rquickjs::String::from_str(ctx.clone(), "{}"),
        ) else {
            return;
        };
        // Events go to listeners only when the previous tick has any (decision 0367).
        let previous = previous_tick(world, tick);
        let events = listen::any(world, previous);
        let q = stage.turns.get(world);
        let mut work: Vec<Turn<'_, '_>> = Vec::with_capacity(q.iter(world).count());
        let mut no_room: Vec<(u64, &str)> = Vec::new();
        for (pos, (e, id, s, state, timers, init, off, menu)) in q.iter(world).enumerate() {
            // Off entities get no turn (decision 0342); their timers wait (see `switch`).
            // While paused only `WhilePaused` entities do (decision 0340).
            if off || (paused && !menu) {
                continue;
            }
            // Scripts that failed to load are skipped (reported once when they failed).
            let Some(path) = scripts.get(s.path.as_str()) else {
                continue;
            };
            let state_js = js_text(&ctx, state.map(|s| s.data.as_str()));
            let timers_js = js_text(&ctx, timers.map(|t| t.data.as_str()));
            // A saved state or timer list the full heap could not take: the turn is skipped,
            // as one without them would run `start` again and write over what was saved.
            if (state.is_some() && state_js.is_none()) || (timers.is_some() && timers_js.is_none()) {
                no_room.push((id.0, path.as_str()));
                continue;
            }
            work.push(Turn {
                pos,
                id: id.0,
                entity: e,
                path: path.as_str(),
                state: state_js,
                timers: timers_js,
                init: js_text(&ctx, init.map(|i| i.data.as_str())),
                slow: None,
                heard: if events {
                    js_text(&ctx, listen::heard(world, e, previous).as_deref())
                } else {
                    None
                },
                out: None,
            });
        }
        // By id; the query position keeps the old (stable) order of repeated ids without the
        // buffer a stable sort allocates.
        work.sort_unstable_by_key(|t| (t.id, t.pos));
        slow_slices(&ctx, world, &mut work);
        lender.lend(world, &mut stage.index);
        for t in &mut work {
            let Ok(module) = modules.get::<_, Object>(t.path) else {
                continue;
            };
            // No contacts is the usual case: nothing is built for it.
            let c = contacts.remove(&t.id);
            if !lender.current(t.id) {
                continue;
            }
            // No `ScriptState` yet means `start` has not run for this entity.
            let is_new = t.state.is_none();
            // Starting state from a spawn call, read by the first turn only. The clones are
            // reference counts of script strings.
            let state_in = t
                .state
                .clone()
                .or_else(|| t.init.clone())
                .unwrap_or_else(|| empty.clone());
            // Slow slices and heard events share the last argument, made only when either
            // is there (both are rare): `[slices, events]`.
            let extra = match (&t.slow, &t.heard) {
                (None, None) => None,
                (slow, heard) => rquickjs::Array::new(ctx.clone()).ok().inspect(|a| {
                    let _ = a.set(0, slow.clone());
                    let _ = a.set(1, heard.clone());
                }),
            };
            let started = engine_host::time::Instant::now();
            let out = call_hook(&ctx, fuel, &stuck, || {
                run.call((
                    module,
                    t.id as f64,
                    state_in,
                    is_new,
                    c,
                    t.timers.clone(),
                    extra.clone(),
                ))
            });
            if let Some(cost) = stage.costs.get_mut(t.path) {
                cost.add(nanos_since(started), out.error.is_some());
            }
            t.out = Some(out);
        }
        lender.take_back(world, &mut stage.index);
        // Results are applied after all calls, when the world is back.
        for t in work {
            let Some(out) = t.out else { continue };
            // Timers are saved even when the turn threw: a one-shot timer that fired is gone,
            // so a failing callback is not called again every tick.
            // The entity may be gone: `crowdPut` and `scatterPut` remove it at once.
            if let Ok(mut entity) = world.get_entity_mut(t.entity) {
                if let Some(data) = out.timers {
                    entity.insert(ScriptTimers { data });
                }
                if let Some(data) = out.state {
                    // Always written the first time, so its presence records that `start` ran.
                    entity.insert(ScriptState { data });
                    entity.remove::<ScriptInit>();
                }
            }
            match out.error {
                Some(message) => script_error(world, stage, store, tick, Some(t.id), t.path, &message),
                None => {
                    stage.repeats.remove(&t.id);
                }
            }
        }
        for (id, path) in no_room {
            let message = format!(
                "out of memory: the script heap ({} MB) is full, so the saved state could not be handed to the script and this turn was skipped",
                MEMORY_LIMIT >> 20
            );
            script_error(world, stage, store, tick, Some(id), path, &message);
        }
    });
    host.restart_if_stuck(world, tick);
}

/// Removes entities whose [`DestroyAt`] tick has come, in id order, calling `onDestroy`
/// first. An `onDestroy` may mark more entities; they go in the next round, up to
/// [`MAX_DESTROY_ROUNDS`] rounds per tick.
fn destroy_marked(world: &mut World, mut host: Option<&mut ScriptHost>, tick: u64, game: u64) {
    // Nothing is marked in most ticks of most scenes: skip building any query.
    if !engine_core::present::any::<DestroyAt>(world) {
        return;
    }
    // A world without scripts has no host to keep the query in; it makes one per tick.
    let mut own = cost::Kept::<cost::DestroyData>::default();
    for _ in 0..MAX_DESTROY_ROUNDS {
        let q = match host.as_deref_mut() {
            Some(h) => h.stage.destroy.get(world),
            None => own.get(world),
        };
        let mut due: Vec<_> = q
            .iter(world)
            .enumerate()
            .filter(|(_, (_, _, d, _, _))| d.tick <= game)
            .map(|(pos, (e, id, _, s, _))| (id.0, pos, e, s.map(|s| s.path.as_str())))
            .collect();
        if due.is_empty() {
            return;
        }
        // Same order as a stable sort by id, without its buffer.
        due.sort_unstable_by_key(|d| (d.0, d.1));
        // The paths are copied (one per destroyed scripted entity) because the world is lent
        // to the script calls below.
        let mut due: Vec<(u64, Entity, Option<String>)> = due
            .into_iter()
            .map(|(id, _, e, path)| (id, e, path.map(str::to_string)))
            .collect();
        with_parts(world, &mut due);
        if let Some(host) = host.as_deref_mut()
            && due.iter().any(|d| d.2.is_some())
        {
            destroy_calls(world, host, tick, &due);
        }
        let mut highest = 0;
        // Function pointers, copied so the world can change while they are called.
        let hooks = world.get_resource::<DestroyHooks>().map(|h| h.0.clone());
        for (id, e, _) in due {
            let notes: Vec<_> = hooks.iter().flatten().flat_map(|hook| hook(world, e)).collect();
            world.despawn(e);
            highest = highest.max(id);
            let mut log = world.resource_mut::<EventLog>();
            for (kind, detail) in notes {
                log.push(tick, kind, Some(id), None, detail);
            }
            log.push(tick, "destroyed", Some(id), None, serde_json::Value::Null);
            if let Some(host) = host.as_deref_mut() {
                host.stage.repeats.remove(&id);
            }
        }
        // Ids are never reused, also for entities from the scene file.
        let next = world.get_resource::<SpawnIds>().map_or(0, |s| s.next);
        world.insert_resource(SpawnIds {
            next: next.max(highest + 1),
        });
    }
}

/// Adds the descendants (through `ChildOf`) of the entities in `due` that are not in it yet,
/// keeping `due` in id order: a destroyed entity takes its parts with it, and each part gets
/// its own `onDestroy` in the same round (decision 0344). A world without `ChildOf` pays one
/// empty query.
fn with_parts(world: &mut World, due: &mut Vec<(u64, Entity, Option<String>)>) {
    let roots: Vec<u64> = due.iter().map(|d| d.0).collect();
    let parts = engine_core::hierarchy::descendants(world, &roots);
    if parts.is_empty() {
        return;
    }
    let mut ids = world.query::<(Entity, &SceneId, Option<&Script>)>();
    let found: BTreeMap<u64, (Entity, Option<String>)> = ids
        .iter(world)
        .filter(|(_, id, _)| parts.binary_search(&id.0).is_ok())
        // One path copy per scripted part, for the same reason as above.
        .map(|(e, id, s)| (id.0, (e, s.map(|s| s.path.clone()))))
        .collect();
    due.extend(found.into_iter().map(|(id, (e, path))| (id, e, path)));
    due.sort_unstable_by_key(|d| d.0);
}

/// `onDestroy` of the scripted entities in `due`, in order.
fn destroy_calls(world: &mut World, host: &mut ScriptHost, tick: u64, due: &[(u64, Entity, Option<String>)]) {
    let ScriptHost {
        scripts,
        bridge,
        spare,
        registry,
        fuel,
        store,
        stage,
        ctx,
        ..
    } = host;
    let lender = Lender {
        spare,
        bridge,
        registry,
        fuel,
    };
    stage.index.refresh(world);
    let mut errors = Vec::new();
    let stuck = Cell::new(false);
    ctx.with(|ctx| {
        let (Ok(destroy), Ok(modules)) = (
            ctx.globals().get::<_, Function>("__destroy"),
            ctx.globals().get::<_, Object>(MODULES),
        ) else {
            return;
        };
        // The state each entity held, as script strings, before the world is lent.
        let states: Vec<Option<rquickjs::String<'_>>> = due
            .iter()
            .map(|(_, e, _)| js_text(&ctx, world.get::<ScriptState>(*e).map(|s| s.data.as_str())))
            .collect();
        lender.lend(world, &mut stage.index);
        for ((id, _, path), state) in due.iter().zip(states) {
            let Some(path) = path.as_deref().and_then(|p| scripts.get(p)) else {
                continue;
            };
            let Ok(module) = modules.get::<_, Object>(path.as_str()) else {
                continue;
            };
            lender.current(*id);
            let state_in = match state {
                Some(s) => s,
                None => match rquickjs::String::from_str(ctx.clone(), "{}") {
                    Ok(s) => s,
                    Err(_) => continue,
                },
            };
            let started = engine_host::time::Instant::now();
            let out = call_hook(&ctx, fuel, &stuck, || {
                destroy.call((module, *id as f64, state_in))
            });
            if let Some(cost) = stage.costs.get_mut(path.as_str()) {
                cost.add(nanos_since(started), out.error.is_some());
            }
            if let Some(message) = out.error {
                errors.push((*id, path.as_str(), message));
            }
        }
        lender.take_back(world, &mut stage.index);
    });
    for (id, path, message) in errors {
        script_error(world, stage, store, tick, Some(id), path, &message);
    }
    host.restart_if_stuck(world, tick);
}

fn vec3_of(v: &[f32]) -> Option<engine_core::spatial::Vec3> {
    match v {
        [x, y, z] => Some(engine_core::spatial::Vec3::new(*x, *y, *z)),
        _ => None,
    }
}

/// A body from a script's channel bytes (-1 leaves a channel unset) and stance 0 to 1.
fn body_of(channels: &[f64], stance: f64) -> std::result::Result<engine_core::spatial::Body, String> {
    let mut body = engine_core::spatial::Body::default();
    if channels.len() > body.channels.len() {
        return Err(format!("at most {} channels", body.channels.len()));
    }
    for (i, &v) in channels.iter().enumerate() {
        if v < 0.0 {
            continue;
        }
        if v.is_nan() || v > 255.0 {
            return Err(format!("channel {i} is {v}; a channel is a byte, 0 to 255"));
        }
        body.channels[i] = v.round() as u8;
        body.set |= 1 << i;
    }
    if !(0.0..=1.0).contains(&stance) {
        return Err(format!("stance {stance} is outside 0 to 1"));
    }
    body.stance = (stance * 65535.0).round() as u16;
    Ok(body)
}
