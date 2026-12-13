//! The Sproutyard operation set: one table of typed operations shared by the CLI
//! (`sproutyard op <name> <json>`) and the MCP server (`sproutyard mcp`), so the two cannot
//! drift apart.
//!
//! Every operation takes a JSON object and returns a JSON object or [`Errors`] (diagnostics
//! as data). Input and output JSON Schemas are generated from the same Rust types that parse
//! and produce them.
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

#[cfg(feature = "anim")]
pub mod anim;
pub mod asset_bench;
pub mod asset_list;
pub mod asset_verdict;
pub mod asset_view;
pub mod assets_reload;
#[cfg(feature = "audio")]
pub mod audio;
pub mod batch;
pub mod bench;
#[cfg(feature = "physics")]
pub mod blast;
pub mod blockout;
pub mod budget;
#[cfg(feature = "cells")]
pub mod cells;
#[cfg(feature = "save")]
pub mod crash;
#[cfg(feature = "nav")]
pub mod crowd;
mod determinism;
pub mod docs;
pub mod edit;
#[cfg(feature = "editor")]
pub mod editor;
pub mod engine;
pub mod explain;
#[cfg(feature = "fluid")]
pub mod fluid;
#[cfg(feature = "generate")]
pub mod generate;
pub mod gltf_scene;
#[cfg(feature = "tilemap")]
pub mod gridmap;
pub mod handoff;
#[cfg(feature = "hands")]
pub mod hands;
pub mod input_bind;
#[cfg(feature = "jobs-ts")]
pub mod jobs_ts;
#[cfg(feature = "script")]
pub mod kits;
pub mod l10n;
#[cfg(feature = "import")]
pub mod library;
pub mod lint;
pub mod listing;
pub mod mcp;
pub mod mods;
#[cfg(feature = "nav")]
pub mod nav;
#[cfg(feature = "netplay")]
pub mod netplay;
pub mod observe;
pub mod observe_frame;
pub mod observe_look;
pub mod orient;
#[cfg(feature = "package")]
pub mod package;
#[cfg(feature = "path")]
pub mod path;
pub mod perf;
pub mod perf_history;
pub mod perf_realistic;
pub mod perf_suite;
#[cfg(feature = "physics")]
pub mod physics_observe;
pub mod playtest;
#[cfg(feature = "pool")]
pub mod pool;
#[cfg(feature = "port")]
pub mod port;
pub mod prefab;
pub mod profile;
pub mod progress;
pub mod project;
pub mod project_ci;
#[cfg(feature = "generate")]
pub mod providers;
#[cfg(all(feature = "anim", feature = "physics"))]
pub mod ragdoll;
pub mod replay;
#[cfg(feature = "save")]
pub mod replay_seek;
#[cfg(feature = "anim")]
pub mod retarget;
#[cfg(feature = "save")]
pub mod save;
mod save_host;
#[cfg(feature = "scatter")]
pub mod scatter;
pub mod scenario;
#[cfg(feature = "script")]
pub mod script;
pub mod session;
pub mod settings;
#[cfg(any(feature = "audio", feature = "starter"))]
pub mod sfx;
pub mod skills;
#[cfg(feature = "audio")]
pub mod sound_check;
pub mod sprite;
pub mod stability;
#[cfg(feature = "starter")]
pub mod starter;
pub mod state;
#[cfg(feature = "physics")]
pub mod structure;
#[cfg(feature = "audio")]
pub mod synth;
#[cfg(feature = "terrain")]
pub mod terrain;
#[cfg(feature = "terrain")]
pub mod terrain_store;
#[cfg(feature = "tilemap")]
pub mod tilemap;
pub mod time;
#[cfg(feature = "timeline")]
pub mod timeline;
#[cfg(feature = "ui3d")]
mod ui3d;
pub mod ui_layout;
pub mod ui_preview;
pub mod upgrade;
#[cfg(feature = "weather")]
pub mod weather;
#[cfg(feature = "terrain")]
pub mod world_recipe;

use engine_core::{Diagnostic, Errors, Registry};
use engine_render::Gpu;
use schemars::JsonSchema;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

pub use engine::{Engine, EngineBuilder};
pub use session::Session;

/// Stable error codes added by this crate.
pub mod codes {
    pub const BAD_INPUT: &str = "agent.bad_input";
    pub const UNKNOWN_OPERATION: &str = "agent.unknown_operation";
    pub const READ_ONLY: &str = "agent.read_only";
    pub const PATH: &str = "agent.path";
    pub const EXISTS: &str = "agent.exists";
    pub const NOT_FOUND: &str = "agent.not_found";
    pub const NO_SESSION: &str = "agent.no_session";
    pub const NO_ENTITY: &str = "agent.no_entity";
    pub const TARGET: &str = "agent.target";
    /// An operation hit an engine bug (a Rust panic). The process keeps serving; a live
    /// session the operation named is closed, because its state may be half-updated.
    pub const PANIC: &str = "agent.panic";
    /// Two modules or two operations of an engine share a name.
    pub const DUPLICATE: &str = "agent.duplicate";
    /// An operation name is not `lower_snake_case`.
    pub const BAD_NAME: &str = "agent.bad_name";
    /// The MCP server was started without this operation (`sproutyard mcp --tools`).
    pub const NOT_ENABLED: &str = "agent.not_enabled";
    /// Something the engine itself should never produce (an output that does not
    /// serialize); reported instead of crashing.
    pub const INTERNAL: &str = "agent.internal";
    /// An asset file named by an asset reload cannot be read or decoded; its old version
    /// stays in use (decision 0540).
    pub const ASSET_RELOAD: &str = "agent.asset_reload";
    /// An answer carried more diagnostics than an agent should read; the rest are counted,
    /// not listed (decision 0657).
    pub const TRUNCATED: &str = "agent.errors_truncated";
    /// A long operation stopped because its caller cancelled it (MCP
    /// `notifications/cancelled`, decision 0668).
    pub const CANCELLED: &str = "agent.cancelled";
}

type Handler = Box<dyn Fn(&mut Agent, Value) -> Result<Value, Errors> + Send + Sync>;

/// Public description of one operation (for `sproutyard ops` and MCP `tools/list`).
#[derive(Debug, Clone, Serialize)]
pub struct OpInfo {
    pub name: &'static str,
    pub description: &'static str,
    /// Changes files or live sessions. Refused in read-only mode.
    pub mutating: bool,
    pub input_schema: Value,
    pub output_schema: Value,
}

/// One operation: its description, schemas and handler. Make it with [`op`].
pub struct Op {
    info: OpInfo,
    handler: Handler,
}

/// Makes an operation from a handler. `I` and `O` derive `Deserialize`/`Serialize` and
/// `JsonSchema`; their doc comments become the schema descriptions. `mutating` means the
/// operation writes files or changes a session (refused in read-only mode). A game passes its
/// operations to [`EngineBuilder::op`].
pub fn op<I, O>(
    name: &'static str,
    description: &'static str,
    mutating: bool,
    f: fn(&mut Agent, I) -> Result<O, Errors>,
) -> Op
where
    I: DeserializeOwned + JsonSchema + 'static,
    O: Serialize + JsonSchema + 'static,
{
    let handler: Handler = Box::new(move |agent, input| {
        let input = if input.is_null() {
            Value::Object(Default::default())
        } else {
            input
        };
        let parsed: I = serde_json::from_value(input).map_err(|e| {
            Errors::from(
                Diagnostic::error(codes::BAD_INPUT, format!("invalid input for `{name}`: {e}")).fix(format!(
                    "see the input schema of `{name}` (`sproutyard ops` or MCP tools/list)"
                )),
            )
        })?;
        let out = f(agent, parsed)?;
        serde_json::to_value(out).map_err(|e| {
            Errors::from(Diagnostic::error(
                codes::INTERNAL,
                format!("the output of `{name}` does not serialize: {e}"),
            ))
        })
    });
    Op {
        info: OpInfo {
            name,
            description,
            mutating,
            input_schema: schemars::schema_for!(I).to_value(),
            output_schema: schemars::schema_for!(O).to_value(),
        },
        handler,
    }
}

/// The optional engine parts (cargo features) compiled into this build (decision 0062).
pub const FEATURES: &[&str] = &[
    #[cfg(feature = "physics")]
    "physics",
    #[cfg(feature = "audio")]
    "audio",
    #[cfg(feature = "anim")]
    "anim",
    #[cfg(feature = "xr")]
    "xr",
    #[cfg(feature = "script")]
    "script",
    #[cfg(feature = "import")]
    "import",
    #[cfg(feature = "pool")]
    "pool",
    #[cfg(feature = "generate")]
    "generate",
    #[cfg(feature = "port")]
    "port",
    #[cfg(feature = "jobs-ts")]
    "jobs-ts",
    #[cfg(feature = "package")]
    "package",
    #[cfg(feature = "save")]
    "save",
    #[cfg(feature = "starter")]
    "starter",
    #[cfg(feature = "ui3d")]
    "ui3d",
    #[cfg(feature = "nav")]
    "nav",
    #[cfg(feature = "path")]
    "path",
    #[cfg(feature = "tilemap")]
    "tilemap",
    #[cfg(feature = "terrain")]
    "terrain",
    #[cfg(feature = "scatter")]
    "scatter",
    #[cfg(feature = "fluid")]
    "fluid",
    #[cfg(feature = "cells")]
    "cells",
    #[cfg(feature = "weather")]
    "weather",
    #[cfg(feature = "net")]
    "net",
    #[cfg(feature = "editor")]
    "editor",
    #[cfg(feature = "netplay")]
    "netplay",
];

/// Every built-in operation compiled into this build, in a stable order.
pub(crate) fn builtin_ops() -> Vec<Op> {
    let groups: Vec<Vec<Op>> = vec![
        project::ops(),
        upgrade::ops(),
        edit::ops(),
        blockout::ops(),
        budget::ops(),
        session::ops(),
        replay::ops(),
        #[cfg(feature = "save")]
        replay_seek::ops(),
        observe::ops(),
        ui_layout::ops(),
        ui_preview::ops(),
        assets_reload::ops(),
        asset_list::ops(),
        asset_bench::ops(),
        asset_verdict::ops(),
        asset_view::ops(),
        orient::ops(),
        #[cfg(feature = "editor")]
        editor::ops(),
        scenario::ops(),
        playtest::ops(),
        bench::ops(),
        input_bind::ops(),
        settings::ops(),
        l10n::ops(),
        mods::ops(),
        #[cfg(feature = "import")]
        library::ops(),
        perf::ops(),
        perf_history::ops(),
        perf_realistic::ops(),
        perf_suite::ops(),
        #[cfg(feature = "jobs-ts")]
        jobs_ts::ops(),
        #[cfg(feature = "generate")]
        providers::ops(),
        #[cfg(feature = "anim")]
        anim::ops(),
        #[cfg(feature = "anim")]
        retarget::ops(),
        #[cfg(all(feature = "anim", feature = "physics"))]
        ragdoll::ops(),
        #[cfg(feature = "ui3d")]
        ui3d::ops(),
        #[cfg(feature = "audio")]
        audio::ops(),
        #[cfg(feature = "audio")]
        sound_check::ops(),
        #[cfg(feature = "nav")]
        nav::ops(),
        #[cfg(feature = "nav")]
        crowd::ops(),
        #[cfg(feature = "hands")]
        hands::ops(),
        sprite::ops(),
        #[cfg(feature = "path")]
        path::ops(),
        #[cfg(feature = "tilemap")]
        tilemap::ops(),
        #[cfg(feature = "tilemap")]
        gridmap::ops(),
        #[cfg(feature = "timeline")]
        timeline::ops(),
        #[cfg(feature = "terrain")]
        terrain::ops(),
        #[cfg(feature = "terrain")]
        terrain_store::ops(),
        #[cfg(feature = "terrain")]
        world_recipe::ops(),
        #[cfg(feature = "scatter")]
        scatter::ops(),
        #[cfg(feature = "physics")]
        blast::ops(),
        #[cfg(feature = "physics")]
        physics_observe::ops(),
        #[cfg(feature = "physics")]
        structure::ops(),
        #[cfg(feature = "fluid")]
        fluid::ops(),
        #[cfg(feature = "cells")]
        cells::ops(),
        #[cfg(feature = "weather")]
        weather::ops(),
        #[cfg(feature = "audio")]
        synth::ops(),
        #[cfg(any(feature = "audio", feature = "starter"))]
        sfx::ops(),
        #[cfg(feature = "generate")]
        generate::ops(),
        #[cfg(feature = "script")]
        script::ops(),
        stability::ops(),
        state::ops(),
        time::ops(),
        determinism::ops(),
        #[cfg(feature = "pool")]
        pool::ops(),
        #[cfg(feature = "port")]
        port::ops(),
        #[cfg(feature = "save")]
        save::ops(),
        #[cfg(feature = "save")]
        crash::ops(),
        prefab::ops(),
        gltf_scene::ops(),
        #[cfg(feature = "script")]
        kits::ops(),
        #[cfg(feature = "package")]
        package::ops(),
        #[cfg(feature = "starter")]
        starter::ops(),
        #[cfg(feature = "netplay")]
        netplay::ops(),
        batch::ops(),
        skills::ops(),
        handoff::ops(),
    ];
    groups.into_iter().flatten().collect()
}

/// Holds the project root, live sessions and (lazily) the GPU between calls.
pub struct Agent {
    root: PathBuf,
    read_only: bool,
    engine: Engine,
    ops: std::sync::Arc<Vec<Op>>,
    pub(crate) sessions: BTreeMap<String, Session>,
    pub(crate) next_session: u64,
    pub(crate) scenes: edit::SceneCache,
    gpu: Option<Gpu>,
    /// Where calls are recorded (the agent benchmark, decision 0655), and how deep the
    /// current call is, so a `batch_run` counts once.
    calls: Option<bench::CallLog>,
    depth: u32,
    /// Per-operation call record, on when the host asks (`record_stats`; the MCP server does).
    stats: Option<budget::CallStats>,
    /// The operation `ops_call` is running, so the records name it rather than the wrapper.
    forwarded: Option<String>,
    /// Progress and cancel for the call that is running, set by the host (decision 0668).
    run: Option<progress::RunControl>,
}

/// The registry a file is checked with ([`Agent::registry_for`]): the engine's own, or a
/// copy that also knows the game's declared components.
pub enum GameRegistry<'a> {
    Engine(&'a Registry),
    Game(Box<Registry>),
}

impl std::ops::Deref for GameRegistry<'_> {
    type Target = Registry;
    fn deref(&self) -> &Registry {
        match self {
            GameRegistry::Engine(r) => r,
            GameRegistry::Game(r) => r,
        }
    }
}

impl Agent {
    /// `root` is the project directory; relative paths in operations resolve against it.
    pub fn new(root: impl Into<PathBuf>, read_only: bool) -> Self {
        Self::with_engine(root, read_only, Engine::standard())
    }

    /// An agent running a game's engine (its own modules and operations added).
    pub fn with_engine(root: impl Into<PathBuf>, read_only: bool, engine: Engine) -> Self {
        Self {
            root: root.into(),
            read_only,
            ops: engine.ops(),
            engine,
            sessions: BTreeMap::new(),
            next_session: 1,
            scenes: edit::SceneCache::default(),
            gpu: None,
            calls: None,
            depth: 0,
            stats: None,
            forwarded: None,
            run: None,
        }
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn read_only(&self) -> bool {
        self.read_only
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Makes every edit take the whole-scene path (tests hold the indexed path against it).
    #[doc(hidden)]
    pub fn whole_scene_edits(&mut self) {
        self.scenes.off = true;
    }

    pub fn registry(&self) -> &Registry {
        self.engine.registry()
    }

    /// The types a file in `dir` (relative to the project root, or absolute) may use: the
    /// engine's, plus the declared components of the game it belongs to (decision 0366). A
    /// game without `components.json` gets the engine's registry itself, with no copy.
    pub fn registry_for(&self, dir: &Path) -> Result<GameRegistry<'_>, Errors> {
        let dir = self.root.join(dir);
        if engine_core::game_data::GameTypes::file_for(&dir).is_none() {
            return Ok(GameRegistry::Engine(self.registry()));
        }
        // Built again per call: declarations are read fresh, and only validation and
        // listing calls of games that declare components pay for it.
        let mut r = engine_core::module::registry_with(&self.engine.modules());
        let game = engine_core::game_data::GameTypes::for_dir(&dir, |n| r.get(n).is_some())?;
        r.set_game(game);
        Ok(GameRegistry::Game(Box::new(r)))
    }

    /// Loads a scene (path relative to the project root) with this agent's engine.
    pub fn load_sim(&self, scene: &str, seed: u64) -> Result<engine_core::Sim, Errors> {
        let path = self.resolve(scene)?;
        self.engine.load_file(&path, scene, seed)
    }

    /// The simulation of a live session (for a game's own operations).
    pub fn session_sim(&mut self, session: &str) -> Result<&mut engine_core::Sim, Errors> {
        session::get_mut(self, session).map(|s| &mut s.sim)
    }

    /// Writes a project file atomically. Refuses files only a person may write.
    pub fn write_file(&self, path: &str, bytes: &[u8]) -> Result<(), Errors> {
        if self.read_only {
            return Err(
                Diagnostic::error(codes::READ_ONLY, format!("cannot write `{path}`: read-only"))
                    .fix("restart without --read-only")
                    .into(),
            );
        }
        write_atomic(&self.resolve(path)?, path, bytes)
    }

    /// Appends one line per outermost call to `log` from now on (`sproutyard op` and
    /// `sproutyard mcp` do it when `SPROUTYARD_CALL_LOG` is set).
    pub fn record_calls(&mut self, log: bench::CallLog) {
        self.calls = Some(log);
    }

    /// Progress reports and the cancel flag for the calls that follow, until set to `None`
    /// (the MCP server sets one per call; decision 0668).
    pub fn set_run_control(&mut self, run: Option<progress::RunControl>) {
        self.run = run;
    }

    /// Long operations call this between units of work: reports `done` of `total` (0 when
    /// not known) to the host when the share moved, and fails with `agent.cancelled` once
    /// the host cancelled the call. Without a host control it does nothing.
    pub fn step(
        &self,
        done: u64,
        total: u64,
        message: impl FnOnce() -> std::borrow::Cow<'static, str>,
    ) -> Result<(), Errors> {
        match &self.run {
            Some(run) => run.step(done, total, message),
            None => Ok(()),
        }
    }

    /// True once the host cancelled the running call.
    pub fn cancelled(&self) -> bool {
        self.run.as_ref().is_some_and(progress::RunControl::cancelled)
    }

    /// Swaps in another engine (a game host that rebuilt its own modules and operations).
    /// Live sessions keep the simulations they already have. The MCP server's
    /// `McpServer::set_engine` calls it and tells clients that the tool list changed.
    pub fn set_engine(&mut self, engine: Engine) {
        self.ops = engine.ops();
        self.engine = engine;
    }

    /// Every operation, in a stable order.
    pub fn operations(&self) -> impl Iterator<Item = &OpInfo> {
        self.ops.iter().map(|o| &o.info)
    }

    /// Records calls per operation from now on, read back with `ops_stats` (the MCP server
    /// turns it on). Bounded by the operation table, not by the number of calls.
    pub fn record_stats(&mut self) {
        self.stats.get_or_insert_with(Default::default);
    }

    /// Runs one operation. Errors are data; this never panics on bad input. An answer's
    /// diagnostics are capped at the outermost call (decision 0657): a scene with thousands
    /// of problems reads back as the first few and a count.
    pub fn call(&mut self, name: &str, input: Value) -> Result<Value, Errors> {
        if self.depth > 0 {
            return self.call_inner(name, input);
        }
        let began = std::time::Instant::now();
        self.depth += 1;
        let result = self.call_inner(name, input).map_err(budget::cap_errors);
        self.depth -= 1;
        let ran = self.forwarded.take();
        let ran = ran.as_deref().unwrap_or(name);
        if let Some(log) = &self.calls {
            log.record(ran, &result, began.elapsed().as_secs_f64() * 1000.0);
        }
        if self.stats.is_some() {
            let known = self.ops.iter().any(|o| o.info.name == ran);
            if let Some(stats) = self.stats.as_mut() {
                stats.record(known, ran, &result);
            }
        }
        result
    }

    fn call_inner(&mut self, name: &str, input: Value) -> Result<Value, Errors> {
        let Some(index) = self.ops.iter().position(|o| o.info.name == name) else {
            let names: Vec<&str> = self.ops.iter().map(|o| o.info.name).collect();
            return Err(
                Diagnostic::error(codes::UNKNOWN_OPERATION, format!("unknown operation `{name}`"))
                    .fix(format!("operations: {}", names.join(", ")))
                    .into(),
            );
        };
        if self.read_only && self.ops[index].info.mutating {
            return Err(Diagnostic::error(
                codes::READ_ONLY,
                format!("`{name}` changes files or sessions and this server is read-only"),
            )
            .fix("use observe_*, scene_validate, scene_run or test_run, or restart without --read-only")
            .into());
        }
        // Scene text left pending by a batch's edits is written before anything else looks at
        // the file (decision 0270).
        if name != "batch_run" && !edit::CACHED_EDITS.contains(&name) {
            self.scenes.flush()?;
            debug_assert!(
                self.sessions
                    .values()
                    .all(|s| s.edits.as_ref().is_none_or(|e| !e.pending())),
                "a batch loads pending session edits before a step that is not an edit"
            );
        }
        // A shared handle to the table lets the handler borrow the agent mutably (and lets
        // `batch_run` call other operations).
        let ops = std::sync::Arc::clone(&self.ops);
        let session = input.get("session").and_then(Value::as_str).map(str::to_string);
        // A panic is an engine bug, but it must not take down the process (an MCP server
        // serves many calls); decision 0032.
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (ops[index].handler)(self, input)));
        result.unwrap_or_else(|payload| {
            let msg = payload
                .downcast_ref::<&str>()
                .map(|s| s.to_string())
                .or_else(|| payload.downcast_ref::<String>().cloned())
                .unwrap_or_else(|| "unknown panic".into());
            let closed = session.filter(|id| self.sessions.remove(id).is_some());
            let mut d = Diagnostic::error(codes::PANIC, format!("`{name}` hit an engine bug: {msg}"));
            d = match closed {
                Some(id) => d.fix(format!(
                    "session `{id}` was closed because its state may be broken; start it again and report the bug"
                )),
                None => d.fix("report the bug with the operation and its input; the server keeps running"),
            };
            Err(d.into())
        })
    }

    /// Resolves a path from an operation. Relative paths are relative to the project root and
    /// may not climb out of it; absolute paths are used as given.
    pub fn resolve(&self, path: &str) -> Result<PathBuf, Errors> {
        let p = Path::new(path);
        if p.is_absolute() {
            return Ok(p.to_path_buf());
        }
        if p.components().any(|c| {
            matches!(
                c,
                Component::ParentDir | Component::Prefix(_) | Component::RootDir
            )
        }) {
            return Err(
                Diagnostic::error(codes::PATH, format!("path `{path}` leaves the project"))
                    .fix("use a path inside the project, relative to its root")
                    .into(),
            );
        }
        Ok(self.root.join(p))
    }

    pub(crate) fn gpu(&mut self) -> Result<&Gpu, Errors> {
        if self.gpu.is_none() {
            self.gpu = Some(Gpu::headless()?);
        }
        self.gpu.as_ref().ok_or_else(Errors::default)
    }
}

/// Reads a text file, with a diagnostic on failure. Scene edits read here: they change the
/// file in the game folder, never a copy laid over it.
pub(crate) fn read_text(path: &Path, shown: &str) -> Result<String, Errors> {
    std::fs::read_to_string(path).map_err(|e| read_error(shown, e))
}

/// Reads a game file to run it, through the file layer (decision 0563): a folder laid over
/// the game folder can replace or add it.
pub(crate) fn read_game_text(path: &Path, shown: &str) -> Result<String, Errors> {
    engine_host::files::read_to_string(path).map_err(|e| read_error(shown, e))
}

fn read_error(shown: &str, e: std::io::Error) -> Errors {
    Errors::from(
        Diagnostic::error(
            engine_core::error::codes::IO_READ,
            format!("cannot read {shown}: {e}"),
        )
        .file(shown)
        .fix("check the path exists and is readable (relative paths start at the project root)"),
    )
}

/// Writes a file atomically (temporary file, then rename) so a crash never leaves half a
/// scene on disk.
/// `v` as pretty JSON text with a final newline, as the engine writes its files.
pub(crate) fn json_text(v: &impl Serialize) -> Result<String, Errors> {
    serde_json::to_string_pretty(v).map(|t| t + "\n").map_err(|e| {
        Errors::from(Diagnostic::error(
            codes::INTERNAL,
            format!("cannot write JSON: {e}"),
        ))
    })
}

pub(crate) fn write_atomic(path: &Path, shown: &str, bytes: &[u8]) -> Result<(), Errors> {
    let err = |e: std::io::Error| {
        Errors::from(
            Diagnostic::error(
                engine_core::error::codes::IO_WRITE,
                format!("cannot write {shown}: {e}"),
            )
            .file(shown),
        )
    };
    // Only a person may write a license declaration (ASSETS-AND-LICENSES.md rule 9) or
    // approve an image for paid 3D generation (decision 0045).
    if let Some(refusal) = path
        .file_name()
        .and_then(|n| engine_core::person_only::refuse_write(&n.to_string_lossy(), shown))
    {
        return Err(refusal.into());
    }
    // Only a person approves an asset (decision 0628); tools may write the other verdicts.
    if let Some(refusal) = path
        .file_name()
        .and_then(|n| engine_core::person_only::refuse_content(&n.to_string_lossy(), bytes, shown))
    {
        return Err(refusal.into());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(err)?;
    }
    let tmp = path.with_extension("tmp-write");
    std::fs::write(&tmp, bytes).map_err(err)?;
    std::fs::rename(&tmp, path).map_err(err)
}

/// Reads an environment variable, falling back to the person's keys file (outside the
/// project) for provider keys and the spend cap (decision 0045).
#[cfg(feature = "generate")]
pub(crate) fn env_lookup(root: &Path) -> impl Fn(&str) -> Option<String> + use<> {
    let root = root.to_path_buf();
    move |name| engine_providers::keys::lookup(&|n| std::env::var(n).ok(), &root, name)
}

/// SHA-256 as lowercase hex.
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// Paging defaults for list results (keeps tool results small).
pub(crate) const DEFAULT_LIMIT: usize = 50;
pub(crate) const MAX_LIMIT: usize = 500;

/// Bytes of items a page holds when the caller gave no `limit` (decision 0657): with the
/// fields around the list, an answer stays under the 2 KB an agent is promised by default.
/// A caller that names a `limit` gets exactly that many items (up to [`MAX_LIMIT`]).
pub(crate) const DEFAULT_PAGE_BYTES: usize = 1400;

/// One page of `items` from `offset`, and the offset of the next page when there is one.
/// Without a `limit` the page ends at [`DEFAULT_PAGE_BYTES`] of JSON or [`DEFAULT_LIMIT`]
/// items, whichever comes first, and holds at least one item.
pub(crate) fn page<T: Clone + Serialize>(
    items: &[T],
    offset: usize,
    limit: Option<usize>,
) -> (Vec<T>, Option<usize>) {
    let start = offset.min(items.len());
    let end = match limit {
        Some(n) => (start + n.clamp(1, MAX_LIMIT)).min(items.len()),
        None => {
            let mut bytes = 0usize;
            let mut end = start;
            while end < items.len() && end - start < DEFAULT_LIMIT {
                bytes += serde_json::to_string(&items[end]).map_or(0, |s| s.len() + 1);
                if bytes > DEFAULT_PAGE_BYTES && end > start {
                    break;
                }
                end += 1;
            }
            end
        }
    };
    (items[start..end].to_vec(), (end < items.len()).then_some(end))
}

#[cfg(test)]
mod panic_tests {
    use super::*;
    use serde_json::json;

    fn boom(_: &mut Agent, _: session::SessionInput) -> Result<session::StopOutput, Errors> {
        panic!("deliberate test panic");
    }

    #[test]
    fn a_panicking_operation_is_an_error_and_the_agent_keeps_serving() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let engine = Engine::builder()
            .op(op("boom", "test only", true, boom))
            .build()
            .unwrap();
        let mut agent = Agent::with_engine(root, false, engine);
        let started = agent
            .call("session_start", json!({ "scene": "drift.scene.json", "seed": 1 }))
            .unwrap();
        let id = started["session"].as_str().unwrap().to_string();
        let err = agent.call("boom", json!({ "session": id })).unwrap_err();
        let text = serde_json::to_string(&err).unwrap();
        assert!(
            text.contains(codes::PANIC) && text.contains("deliberate test panic"),
            "{text}"
        );
        assert!(
            agent.sessions.is_empty(),
            "the possibly broken session was closed"
        );
        // The server keeps working.
        assert!(agent.call("session_list", json!({})).is_ok());
        assert!(
            agent
                .call("scene_validate", json!({ "scene": "drift.scene.json" }))
                .is_ok()
        );
    }
}
