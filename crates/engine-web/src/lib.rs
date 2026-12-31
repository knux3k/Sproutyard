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
#[cfg(target_arch = "wasm32")]
pub mod play;

/// The folder a page's game is mounted on. A page has no disk, so any absolute path would
/// do; one fixed name keeps error messages the same between runs.
pub const GAME_ROOT: &str = "/game";

/// The simulation modules of a web build, in the order a native build runs them
/// (`engine-agent`'s standard list). Left out, because a page does not have what it needs:
/// the development console (a tools feature, never in a shipped game). TypeScript jobs run
/// in wasmtime natively and in the browser's own WebAssembly in a page (decision 0759).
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
            // In a page, job modules run in the browser's own WebAssembly (decision 0759).
            Box::new(engine_jobs_ts::JobsModule),
            Box::new(engine_save::SaveModule::default()),
            Box::new(engine_line::LineModule),
            Box::new(engine_nav::NavModule),
            Box::new(engine_nav::crowd::CrowdModule),
            Box::new(engine_path::PathModule),
            Box::new(engine_timeline::TimelineModule),
            Box::new(engine_tilemap::TileMapModule),
            Box::new(engine_tilemap::GridMapModule),
            Box::new(engine_terrain::TerrainModule),
            Box::new(engine_fluid::FluidModule),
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

/// A scenario as a `*.test.json` names it: scene, input recording, ticks, seed, and whether
/// it saves (`saves`: a folder natively; in a page, a fresh folder in memory, decision 0755).
/// Paths are relative to the game folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scenario {
    pub scene: String,
    pub input: Option<String>,
    pub ticks: u64,
    pub seed: u64,
    pub saves: bool,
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
            saves: v.get("saves").is_some(),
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

/// Loads `scene` (relative to the game folder `root`) as an observing host does
/// (`Engine::load_text` in the agent crate), so the worlds and their hashes are alike.
pub fn load(root: &Path, scene: &str, seed: u64) -> Result<engine_core::Sim, String> {
    let scene_path = root.join(scene);
    let text =
        engine_host::files::read_to_string(&scene_path).map_err(|e| format!("cannot read {scene}: {e}"))?;
    let dir = scene_path
        .parent()
        .map_or_else(|| root.to_path_buf(), Path::to_path_buf);
    let mut sim = engine_core::Sim::with_modules(&text, Some(scene), seed, modules(), dir)
        .map_err(|e| e.to_string())?;
    engine_core::debug::install(&mut sim.world);
    sim.world.init_resource::<engine_core::debug::DebugShapes>();
    Ok(sim)
}

/// Runs a scenario of the game in `root`: loads the scene, queues the input recording, runs
/// the ticks, hashes the state. The same steps as the `scenario_run` operation, without the
/// assertions. A scenario that saves writes into a new folder in memory.
pub fn run(root: &Path, s: &Scenario) -> Result<Outcome, String> {
    let store = s
        .saves
        .then(|| engine_save::SaveStore::in_memory(engine_save::MemoryFolder::new()));
    run_with(root, s, store)
}

/// [`run`] with the save folder `store` (`None`: no saves), the way the `scenario_run`
/// operation runs a scenario with `saves`: the save host answers after every tick and writes
/// before the next one, so the slot actions land on the same tick on every machine.
pub fn run_with(root: &Path, s: &Scenario, store: Option<engine_save::SaveStore>) -> Result<Outcome, String> {
    let mut sim = load(root, &s.scene, s.seed)?;
    if let Some(input) = &s.input {
        let events = engine_input::load_events(&root.join(input), input).map_err(|e| e.to_string())?;
        if !events.is_empty() {
            engine_input::feed(&mut sim.world, &events).map_err(|e| e.to_string())?;
        }
    }
    match store {
        Some(store) => {
            let mut host = saves(store, &mut sim)?;
            for _ in 0..s.ticks {
                sim.step();
                let events = host.after_step(&mut sim);
                if !events.is_empty() {
                    engine_input::feed(&mut sim.world, &events).map_err(|e| e.to_string())?;
                }
            }
            if let Some(problem) = host.problems.first() {
                return Err(problem.clone()); // one message, handed on
            }
        }
        None => sim.run(s.ticks),
    }
    Ok(Outcome {
        state_hash: sim.state_hash(),
        tick: sim.tick(),
        entities: usize::try_from(sim.world.entities().len()).unwrap_or(usize::MAX),
    })
}

/// A save host for `sim` on `store` that writes before the next tick, with the first slot
/// actions queued.
pub fn saves(
    store: engine_save::SaveStore,
    sim: &mut engine_core::Sim,
) -> Result<engine_save::SaveHost, String> {
    let registry = Arc::new(registry_with(sim.modules()));
    let mut host =
        engine_save::SaveHost::with_store(store, sim, registry, true).map_err(|e| e.to_string())?;
    // Both callers are live: a page a player plays, or a scenario's own folder in memory. A
    // page never replays a recording into its saves (decision 0916).
    host.allow_deletes();
    let events = host.attach(sim);
    engine_input::feed(&mut sim.world, &events).map_err(|e| e.to_string())?;
    Ok(host)
}

/// A picture of `sim` as it is now, `width` by `height`, drawn offscreen from its first
/// camera and read back as tight RGBA8 rows (sRGB). The same code natively and in a page, so
/// the browser test compares like with like (decision 0589). Awaits the GPU instead of
/// blocking, which a page cannot do.
pub async fn picture(
    gpu: &engine_render::Gpu,
    sim: &engine_core::Sim,
    width: u32,
    height: u32,
) -> Result<Vec<u8>, String> {
    let frame = engine_render::extract(&sim.world);
    let cam = engine_render::gpu::pick_camera(&frame, None).map_err(|e| e.to_string())?;
    // The renderer keeps its own base folder for the files it loads: one short path, copied.
    let dir = sim
        .world
        .get_resource::<engine_core::module::SceneDir>()
        .map(|d| d.0.clone())
        .unwrap_or_default();
    let mut off = engine_render::Offscreen::new(gpu, width, height, 1, dir);
    off.render_view(gpu, &frame, cam.view(width as f32 / height as f32))
        .map_err(|e| e.to_string())?;
    off.read_pixels_async(gpu).await.map_err(|e| e.to_string())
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
