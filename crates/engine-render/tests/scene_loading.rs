//! Loading without freezing (AST-8, decisions 0552 and 0553): a scene change to a scene with
//! 500 MB of assets runs with no long frame, the ticks are the same as loading inside the
//! step, and memory is flat over ten changes. Driven like the window loop drives it, on an
//! offscreen target. Skips without a GPU adapter unless SPROUTYARD_REQUIRE_GPU=1.

#[path = "support/materials.rs"]
mod materials;

use engine_core::Sim;
use engine_core::module::SceneChange;
use engine_render::loading::{LoadStep, SceneLoading};
use engine_render::{Gpu, Offscreen, extract};
use materials::{Material, Mesh, glb, texture};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Longest frame allowed while the heavy scene loads on lavapipe (the software renderer the
/// package names), debug build. Loading it in place takes tens of seconds in one frame.
const FRAME_LIMIT: Duration = Duration::from_millis(250);
/// The same on any other adapter. One model still uploads whole in one frame, and Windows'
/// software adapter (WARP) in a debug build took 0.88 s for one 2048 x 2048 texture with its
/// mip levels on a hosted runner, against about 0.05 s on lavapipe.
const OTHER_FRAME_LIMIT: Duration = Duration::from_millis(2500);

/// The frame limit for `gpu`'s adapter.
fn frame_limit(gpu: &Gpu) -> Duration {
    let info = gpu.adapter.get_info();
    if info.backend == wgpu::Backend::Vulkan && info.name.contains("llvmpipe") {
        FRAME_LIMIT
    } else {
        OTHER_FRAME_LIMIT
    }
}
const SIZE: (u32, u32) = (160, 90);
/// A 2048 x 2048 texture is 16 MiB on the GPU, about 21 MiB with its mip levels.
const TEXTURE: u32 = 2048;
const MIB: u64 = 1 << 20;

/// Held by the tests that load hundreds of megabytes: `memory_is_flat_over_ten_changes`
/// reads the whole process's resident memory, so another heavy test running beside it shows
/// up as a trend that depends only on how the two happen to overlap.
static HEAVY: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn gpu() -> Option<Gpu> {
    match Gpu::headless() {
        Ok(g) => Some(g),
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

/// A folder of generated scenes and models, removed when dropped.
struct Folder(PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn quad() -> Mesh {
    Mesh {
        pos: vec![
            [-0.5, -0.5, 0.0],
            [0.5, -0.5, 0.0],
            [0.5, 0.5, 0.0],
            [-0.5, 0.5, 0.0],
        ],
        nrm: vec![[0.0, 0.0, 1.0]; 4],
        uv: vec![[0.0, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]],
        idx: vec![0, 1, 2, 0, 2, 3],
    }
}

fn camera() -> Value {
    json!({ "id": 1, "name": "camera", "components": {
        "Camera": { "clear_color": { "r": 0.1, "g": 0.1, "b": 0.1, "a": 1.0 },
            "projection": { "Perspective": { "fov_y_degrees": 60.0, "near": 0.1, "far": 100.0 } } },
        "Transform": { "translation": { "x": 0.0, "y": 0.0, "z": 12.0 },
            "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 }, "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } } } })
}

fn scene(models: &[String]) -> String {
    let mut entities = vec![camera()];
    for (i, m) in models.iter().enumerate() {
        let (x, y) = ((i % 6) as f32 * 1.2 - 3.0, (i / 6) as f32 * 1.2 - 2.0);
        entities.push(json!({ "id": 10 + i, "name": format!("m{i}"), "components": {
            "Model": { "asset": m },
            "Transform": { "translation": { "x": x, "y": y, "z": 0.0 },
                "rotation": { "x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0 }, "scale": { "x": 1.0, "y": 1.0, "z": 1.0 } } } }));
    }
    json!({ "format": "marionette.scene", "version": 1,
        "resources": { "LoadingCard": { "image": "", "background": { "r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0 },
            "bar": { "r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0 }, "tips": ["Loading"] } },
        "entities": entities })
    .to_string()
}

/// `light.scene.json` (one small model) and `heavy.scene.json` (`heavy` models, each with its
/// own 2048 x 2048 texture file: same pixels, separate files, so each is loaded and uploaded).
fn folder(name: &str, heavy: usize) -> Folder {
    let dir = std::env::temp_dir().join(format!("scene-loading-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let small = Material {
        base: Some(texture(8, |u, v| [(u * 255.0) as u8, (v * 255.0) as u8, 90, 255])),
        ..Material::default()
    };
    std::fs::write(dir.join("small.glb"), glb("small", &quad(), &small)).unwrap();
    let big = Material {
        base: Some(texture(TEXTURE, |u, v| {
            [(u * 255.0) as u8, (v * 255.0) as u8, 200, 255]
        })),
        ..Material::default()
    };
    let bytes = glb("big", &quad(), &big);
    let names: Vec<String> = (0..heavy).map(|i| format!("big-{i:02}.glb")).collect();
    for n in &names {
        std::fs::write(dir.join(n), &bytes).unwrap();
    }
    std::fs::write(dir.join("light.scene.json"), scene(&["small.glb".into()])).unwrap();
    std::fs::write(dir.join("heavy.scene.json"), scene(&names)).unwrap();
    Folder(dir)
}

/// The window loop's order for one frame: a tick unless loading, the loading step, a
/// prepare step while loading (the world drawn under the card on its last frame), render.
/// Returns how long the frame took.
fn frame(gpu: &Gpu, off: &mut Offscreen, sim: &mut Sim, loading: &mut SceneLoading, tick: bool) -> Duration {
    let start = Instant::now();
    if tick && !loading.busy() {
        sim.step();
    }
    let step = loading.update(sim, off.models_loading());
    let mut f = extract(&sim.world);
    if step == LoadStep::Done {
        off.trim(&f);
    }
    // A loading frame prepares a step at a time and draws the world only on its last frame,
    // under the card (decision 0919).
    if loading.busy() {
        let (_, left) = off.renderer.prepare_step(&f);
        loading.prepared(left);
        if loading.draw_world() {
            f.ui.extend(loading.draws(SIZE.0 as f32, SIZE.1 as f32));
            off.render(gpu, &f, None).unwrap();
        } else {
            // The card's frame: a loop submits it, and with it the step's uploads.
            gpu.queue.submit([]);
        }
    } else {
        off.render(gpu, &f, None).unwrap();
        loading.prepared(0);
    }
    start.elapsed()
}

fn change(sim: &mut Sim, dir: &Path, file: &str) {
    sim.world.insert_resource(SceneChange {
        path: dir.join(file).to_string_lossy().into_owned(),
    });
}

/// Runs frames until the loading started by the tick before ends; returns the longest frame
/// and how many frames it took.
fn load(gpu: &Gpu, off: &mut Offscreen, sim: &mut Sim, loading: &mut SceneLoading) -> (Duration, u32) {
    let mut longest = frame(gpu, off, sim, loading, true);
    let mut frames = 1;
    while loading.busy() {
        longest = longest.max(frame(gpu, off, sim, loading, false));
        frames += 1;
        // A loop waits for the display here; without it a slow GPU is asked thousands of times.
        std::thread::sleep(Duration::from_millis(1));
        assert!(frames < 100_000, "loading never ended");
    }
    (longest, frames)
}

fn start(dir: &Path) -> Sim {
    let text = std::fs::read_to_string(dir.join("light.scene.json")).unwrap();
    let mut sim =
        Sim::with_modules(&text, None, 4, std::sync::Arc::new(Vec::new()), dir.to_path_buf()).unwrap();
    sim.hold_scene_changes(true);
    sim
}

#[test]
fn five_hundred_megabytes_load_without_a_long_frame_and_the_same_ticks() {
    let _heavy = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
    let Some(gpu) = gpu() else { return };
    let dir = folder("heavy", 24);
    let mut sim = start(&dir.0);
    let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, 1, dir.0.clone());
    off.set_streaming(true);
    let mut loading = SceneLoading::new();
    for _ in 0..3 {
        frame(&gpu, &mut off, &mut sim, &mut loading, true);
    }
    change(&mut sim, &dir.0, "heavy.scene.json");
    let (longest, frames) = load(&gpu, &mut off, &mut sim, &mut loading);
    let bytes = off.asset_bytes();
    let limit = frame_limit(&gpu);
    eprintln!(
        "heavy scene on {}: {} MiB on the GPU in {frames} frames, longest {longest:?} (limit {limit:?})",
        gpu.describe(),
        bytes / MIB
    );
    assert!(
        bytes >= 500 * MIB,
        "the scene holds 500 MB of assets: {} MiB",
        bytes / MIB
    );
    assert!(frames > 2, "the models arrive over several frames");
    assert!(longest < limit, "longest frame {longest:?}, limit {limit:?}");
    for _ in 0..5 {
        frame(&gpu, &mut off, &mut sim, &mut loading, true);
    }

    // The same ticks loading inside the step, with no frames at all.
    let mut plain = start(&dir.0);
    plain.hold_scene_changes(false);
    plain.run(3);
    change(&mut plain, &dir.0, "heavy.scene.json");
    plain.run(6);
    assert_eq!(sim.tick(), plain.tick());
    assert_eq!(sim.state_hash(), plain.state_hash());
}

/// Resident memory of this process, Linux only.
fn resident() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4096)
}

#[test]
fn memory_is_flat_over_ten_changes() {
    let _heavy = HEAVY.lock().unwrap_or_else(|e| e.into_inner());
    let Some(gpu) = gpu() else { return };
    let dir = folder("flat", 6);
    let mut sim = start(&dir.0);
    let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, 1, dir.0.clone());
    off.set_streaming(true);
    let mut loading = SceneLoading::new();
    frame(&gpu, &mut off, &mut sim, &mut loading, true);
    let light = off.asset_bytes();
    let mut after = Vec::new();
    let mut objects = Vec::new();
    for i in 0..10 {
        let next = if i % 2 == 0 {
            "heavy.scene.json"
        } else {
            "light.scene.json"
        };
        change(&mut sim, &dir.0, next);
        load(&gpu, &mut off, &mut sim, &mut loading);
        frame(&gpu, &mut off, &mut sim, &mut loading, true);
        gpu.device.poll(wgpu::PollType::wait_indefinitely()).unwrap();
        after.push((off.asset_bytes(), off.cached_assets(), resident()));
        objects.push(gpu.live_objects());
    }
    eprintln!("GPU objects after each change: {objects:?}");
    eprintln!("after each change (asset bytes, cached assets, resident): {after:?}");
    // Back on the light scene, only its model stays; the heavy scene holds the same each time.
    for (i, (bytes, cached, _)) in after.iter().enumerate() {
        if i % 2 == 1 {
            assert_eq!((*bytes, *cached), (light, 1), "change {i}");
        } else {
            assert_eq!((*bytes, *cached), (after[0].0, 6), "change {i}");
        }
    }
    // GPU objects: the same on every return to the same scene after the first round.
    for i in 2..10 {
        assert_eq!(objects[i], objects[i - 2], "GPU objects after change {i}");
    }
    // Process memory shows no trend: the last five changes peak no higher than the first five
    // (allocator noise allowed).
    let peak = |r: &[(u64, usize, Option<u64>)]| r.iter().filter_map(|a| a.2).max();
    if let (Some(first), Some(last)) = (peak(&after[..5]), peak(&after[5..])) {
        assert!(
            last <= first + 64 * MIB,
            "resident memory grew from {} to {} MiB",
            first / MIB,
            last / MIB
        );
    }
}

#[test]
fn the_model_cache_keeps_under_its_cap() {
    let Some(gpu) = gpu() else { return };
    let dir = folder("cap", 4);
    let mut sim = start(&dir.0);
    let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, 1, dir.0.clone());
    let mut loading = SceneLoading::new();
    change(&mut sim, &dir.0, "heavy.scene.json");
    load(&gpu, &mut off, &mut sim, &mut loading);
    let four = off.asset_bytes();
    // Back to the light scene without trimming: the cap drops the models no frame draws.
    off.set_model_cap(four / 2);
    sim.hold_scene_changes(false);
    change(&mut sim, &dir.0, "light.scene.json");
    sim.step();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert!(
        off.asset_bytes() <= four / 2,
        "{} > {}",
        off.asset_bytes(),
        four / 2
    );
    assert!(off.cached_assets() >= 1);
}

/// A hidden window draws no frame (decision 0970): the change still installs and ticks go
/// on, and the card waits for the models once frames are drawn again. No GPU needed.
#[test]
fn a_change_installs_and_ticks_go_on_while_nothing_is_drawn() {
    let dir = folder("unseen", 1);
    let mut sim = start(&dir.0);
    let mut loading = SceneLoading::new();
    sim.step();
    change(&mut sim, &dir.0, "heavy.scene.json");
    sim.step();
    assert!(sim.held_scene_change().is_some());
    let start = Instant::now();
    while !loading.update_unseen(&mut sim) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "the scene never installed"
        );
        std::thread::yield_now();
    }
    assert!(sim.held_scene_change().is_none(), "ticks may run again");
    let tick = sim.tick();
    sim.step();
    assert_eq!(sim.tick(), tick + 1);
    assert!(!loading.update_unseen(&mut sim), "installed once");
    // Seen again: the models are still owed, then a prepared frame ends the loading.
    assert_eq!(loading.update(&mut sim, 1), LoadStep::Busy);
    loading.prepared(0);
    // One frame draws the world under the card, then the loading ends.
    assert_eq!(loading.update(&mut sim, 0), LoadStep::Busy);
    assert!(loading.draw_world());
    assert_eq!(loading.update(&mut sim, 0), LoadStep::Done);
}

/// A save load begun while nothing is drawn, here over a scene change still waiting for its
/// models: it is built and put in place, and ticks go on (decision 0970). No GPU needed.
#[test]
fn a_save_load_installs_while_nothing_is_drawn() {
    let dir = folder("unseen-load", 0);
    let mut sim = start(&dir.0);
    let mut loading = SceneLoading::new();
    sim.step();
    let saved = sim.save_state();
    let saved_tick = sim.tick();
    change(&mut sim, &dir.0, "heavy.scene.json");
    sim.step();
    let install = |loading: &mut SceneLoading, sim: &mut Sim| {
        let start = Instant::now();
        while !loading.update_unseen(sim) || sim.building() {
            assert!(start.elapsed() < Duration::from_secs(60), "never installed");
            std::thread::yield_now();
        }
    };
    install(&mut loading, &mut sim);
    assert!(loading.uploading());
    sim.begin_restore(std::sync::Arc::new(saved));
    assert!(sim.building());
    install(&mut loading, &mut sim);
    assert!(sim.take_restore_result().unwrap().is_ok());
    assert_eq!(sim.tick(), saved_tick);
    sim.step();
    assert_eq!(sim.tick(), saved_tick + 1);
}

/// A module whose every init takes `0` (a heavy bake or script compile).
struct SlowInit(Duration);

impl engine_core::Module for SlowInit {
    fn name(&self) -> &'static str {
        "slow_init"
    }
    fn init(&self, _world: &mut bevy_ecs::world::World) -> engine_core::Result<()> {
        std::thread::sleep(self.0);
        Ok(())
    }
}

#[test]
fn frames_go_on_while_a_slow_init_builds_the_next_world() {
    let Some(gpu) = gpu() else { return };
    let dir = folder("slow-init", 0);
    let text = std::fs::read_to_string(dir.0.join("light.scene.json")).unwrap();
    let init = Duration::from_millis(600);
    let modules: engine_core::Modules =
        std::sync::Arc::new(vec![Box::new(SlowInit(init)) as Box<dyn engine_core::Module>]);
    let mut sim = Sim::with_modules(&text, None, 4, modules, dir.0.clone()).unwrap();
    sim.hold_scene_changes(true);
    let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, 1, dir.0.clone());
    off.set_streaming(true);
    let mut loading = SceneLoading::new();
    for _ in 0..3 {
        frame(&gpu, &mut off, &mut sim, &mut loading, true);
    }
    let tick = sim.tick();
    change(&mut sim, &dir.0, "light.scene.json");
    let began = Instant::now();
    let (longest, frames) = load(&gpu, &mut off, &mut sim, &mut loading);
    let took = began.elapsed();
    eprintln!("a {init:?} init: {frames} frames in {took:?}, longest {longest:?}");
    assert!(took >= init, "the init ran");
    assert!(
        longest < init / 2,
        "longest frame {longest:?} while a {init:?} init ran"
    );
    assert!(frames >= 4, "frames went on during the build: {frames}");
    assert_eq!(sim.tick(), tick + 1, "no tick ran while it built");
}

#[test]
fn a_loop_that_ends_during_a_build_waits_for_it_and_leaves_no_thread() {
    // No GPU needed: the loop closes before it draws again.
    let dir = folder("close", 0);
    let text = std::fs::read_to_string(dir.0.join("light.scene.json")).unwrap();
    let init = Duration::from_millis(300);
    let modules: engine_core::Modules =
        std::sync::Arc::new(vec![Box::new(SlowInit(init)) as Box<dyn engine_core::Module>]);
    let mut sim = Sim::with_modules(&text, None, 4, std::sync::Arc::clone(&modules), dir.0.clone()).unwrap();
    sim.hold_scene_changes(true);
    let mut loading = SceneLoading::new();
    sim.step();
    let before = sim.state_hash();
    change(&mut sim, &dir.0, "heavy.scene.json");
    sim.step();
    assert_eq!(loading.update(&mut sim, 0), LoadStep::Busy);
    assert!(sim.building(), "the build runs");
    // The window closes (or the session ends) now.
    let began = Instant::now();
    loading.finish(&mut sim);
    assert!(began.elapsed() < init * 4, "it waited for one build, no more");
    assert!(!loading.busy() && !sim.building());
    assert!(sim.held_scene_change().is_none());
    assert_ne!(sim.state_hash(), before, "the new world is in place");
    assert_eq!(
        std::sync::Arc::strong_count(&modules),
        2,
        "only the sim and this test hold the modules: the build thread is gone"
    );
}
