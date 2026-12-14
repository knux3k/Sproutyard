//! Sproutyard in a web page (roadmap PLT-2, decisions 0587 and 0588).
//!
//! The simulation built for WebAssembly: the same modules a native build runs (minus the
//! ones that need the operating system, listed in [`modules`]), game files read from a pack
//! held in memory ([`mount`]), and a scenario run to the same state hash a native build gets
//! ([`run_test`]). Scripts run in QuickJS compiled to WebAssembly with the rest (decision
//! 0587), so their numbers come from the same code on both sides.
//!
//! Nothing here is web-only: the same functions run natively, and the tests in `tests/`
//! compare the two builds' hashes.
//!
//! Ownership: [`mount`] hands the pack's bytes to the host's file layer, which keeps them for
//! the life of the page; a run owns its [`engine_core::Sim`] and drops it when it returns.

#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use engine_core::module::{Module, Modules, registry_with};

#[cfg(target_arch = "wasm32")]
mod bind;

/// The folder a page's game is mounted on. A page has no disk, so any absolute path would
/// do; one fixed name keeps error messages the same between runs.
pub const GAME_ROOT: &str = "/game";

/// The simulation modules of a web build, in the order a native build runs them
/// (`engine-agent`'s standard list). Left out, because they need what a page does not have:
/// the development console (a tools feature, never in a shipped game) and TypeScript jobs
/// (they compile to WebAssembly and run in wasmtime; in a page they would run in the
/// browser's own WebAssembly, which is the pending part `jobs` of PLT-2).
pub fn modules() -> Modules {
    Arc::new_cyclic(|weak: &std::sync::Weak<Vec<Box<dyn Module>>>| {
        // A weak handle: the list owns the script module, so a strong one would be a cycle.
        let weak = std::sync::Weak::clone(weak);
        let script = engine_script::ScriptModule::new(move || {
            weak.upgrade().map(|m| registry_with(&m)).unwrap_or_default()
        });
        vec![
            Box::new(engine_input::InputModule) as Box<dyn Module>,
            Box::new(engine_settings::SettingsModule),
            Box::new(engine_physics::PhysicsModule),
            Box::new(engine_audio::AudioModule),
            Box::new(script),
            Box::new(engine_anim::AnimModule),
            Box::new(engine_xr::XrModule),
            Box::new(engine_hands::HandsModule),
            Box::new(engine_ui3d::Ui3dModule),
            Box::new(engine_save::SaveModule::default()),
            Box::new(engine_line::LineModule),
            Box::new(engine_nav::NavModule),
            Box::new(engine_nav::crowd::CrowdModule),
            Box::new(engine_path::PathModule),
            Box::new(engine_timeline::TimelineModule),
            Box::new(engine_tilemap::TileMapModule),
            Box::new(engine_tilemap::GridMapModule),
            Box::new(engine_cells::CellsModule),
            Box::new(engine_net::NetModule),
        ]
    })
}

/// Mounts a pack (the bytes of a `game.pack`) on [`GAME_ROOT`]: every later read of a game
/// file under it comes from the pack.
pub fn mount(pack: Vec<u8>) -> Result<(), String> {
    engine_host::files::mount_memory(Path::new(GAME_ROOT), "game.pack", pack).map_err(|e| e.to_string())
}

/// A scenario as a `*.test.json` names it: scene, input recording, ticks, seed. Paths are
/// relative to the game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scenario {
    pub scene: String,
    pub input: Option<String>,
    pub ticks: u64,
    pub seed: u64,
}

impl Scenario {
    /// Reads the fields a run needs from scenario text; assertions are the test runner's
    /// business and are ignored here.
    pub fn parse(text: &str, shown: &str) -> Result<Self, String> {
        let v: serde_json::Value = serde_json::from_str(text).map_err(|e| format!("{shown}: {e}"))?;
        let scene = v
            .get("scene")
            .and_then(|s| s.as_str())
            .ok_or_else(|| format!("{shown}: no `scene`"))?
            .to_string();
        Ok(Self {
            scene,
            input: v.get("input").and_then(|s| s.as_str()).map(str::to_string),
            ticks: v.get("ticks").and_then(|t| t.as_u64()).unwrap_or(1000),
            seed: v.get("seed").and_then(|s| s.as_u64()).unwrap_or(1),
        })
    }
}

/// What a run ends with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    pub state_hash: String,
    pub tick: u64,
    pub entities: usize,
}

impl Outcome {
    /// One line of JSON, the form a page reads.
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "state_hash": self.state_hash,
            "tick": self.tick,
            "entities": self.entities,
        })
        .to_string()
    }
}

/// Runs a scenario of the game in `root`: loads the scene, queues the input recording, runs
/// the ticks, hashes the state. The same steps as the `scenario_run` operation, without the
/// assertions.
pub fn run(root: &Path, s: &Scenario) -> Result<Outcome, String> {
    let scene_path = root.join(&s.scene);
    let text = engine_host::files::read_to_string(&scene_path)
        .map_err(|e| format!("cannot read {}: {e}", s.scene))?;
    let dir = scene_path
        .parent()
        .map_or_else(|| root.to_path_buf(), Path::to_path_buf);
    let mut sim = engine_core::Sim::with_modules(&text, Some(&s.scene), s.seed, modules(), dir)
        .map_err(|e| e.to_string())?;
    // As an observing host loads a scene (`Engine::load_text`), so the worlds are alike.
    engine_core::debug::install(&mut sim.world);
    sim.world.init_resource::<engine_core::debug::DebugShapes>();
    if let Some(input) = &s.input {
        let events = engine_input::load_events(&root.join(input), input).map_err(|e| e.to_string())?;
        if !events.is_empty() {
            engine_input::feed(&mut sim.world, &events).map_err(|e| e.to_string())?;
        }
    }
    sim.run(s.ticks);
    Ok(Outcome {
        state_hash: sim.state_hash(),
        tick: sim.tick(),
        entities: usize::try_from(sim.world.entities().len()).unwrap_or(usize::MAX),
    })
}

/// Runs the scenario file `test` (relative to the game folder `root`).
pub fn run_test(root: &Path, test: &str) -> Result<Outcome, String> {
    let text = engine_host::files::read_to_string(&root.join(test))
        .map_err(|e| format!("cannot read {test}: {e}"))?;
    run(root, &Scenario::parse(&text, test)?)
}

/// A pack of every file under `dir` (relative names with `/`), the way a page receives a
/// game: for tests and for the web package target.
pub fn pack_folder(dir: &Path) -> Result<Vec<u8>, String> {
    let mut writer = engine_host::pack::Writer::new();
    let mut stack: Vec<PathBuf> = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = std::fs::read_dir(&d).map_err(|e| format!("{}: {e}", d.display()))?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = path.strip_prefix(dir).map_err(|e| e.to_string())?;
            let name = rel
                .components()
                .map(|c| c.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = std::fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            writer.file(&name, bytes).map_err(|e| e.to_string())?;
        }
    }
    Ok(writer.to_bytes(true))
}
