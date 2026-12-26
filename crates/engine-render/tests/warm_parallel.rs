//! Warm-up on several threads (decision 0904): the first frame of a scene with many pipeline
//! variants and stored game shaders makes the same pipelines and the same picture whether
//! its pipelines are built on one thread or on several. The timed test (ignored) gives the
//! numbers of the decision: run it in release with
//! `cargo test --release -p engine-render --test warm_parallel -- --ignored --nocapture`.
//! GPU tests: they skip (pass with a note) when no GPU adapter exists, unless
//! SPROUTYARD_REQUIRE_GPU=1.

use engine_core::shader::GameShaders;
use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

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

/// The showcase scene (many models and material variants) with a tone curve (so every
/// variant is wanted in the floating-point target too), cut-outs under multisampling, and
/// `shaders` stored game shaders of different kinds, none of them drawn.
fn big_scene(shaders: usize) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/showcase.scene.json")).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.world
        .insert_resource(engine_core::spatial::ToneMapping { exposure: 1.0 });
    sim.world.insert_resource(engine_core::spatial::ToneCurve {
        kind: engine_core::spatial::ToneCurveKind::Neutral,
    });
    sim.world.insert_resource(engine_core::post::AntiAliasing {
        cutouts: true,
        ..Default::default()
    });
    let kinds = [
        "",
        "// @blend alpha\n",
        "// @blend additive\n",
        "// @double_sided\n",
        "// @cut_shadows\n",
    ];
    let mut store = GameShaders::default();
    for i in 0..shaders {
        let head = kinds[i % kinds.len()];
        // A vertex function on every other shader adds its shadow pipeline.
        let vertex = if i % 2 == 0 {
            format!(
                "fn vertex(v: ptr<function, Vertex>) {{ (*v).position.y += {}.0 * 0.001; }}\n",
                i
            )
        } else {
            String::new()
        };
        let source = format!(
            "{head}{vertex}fn surface(s: ptr<function, Surface>, i: SurfaceIn) {{ (*s).base_color = vec4<f32>(game.params[0].xyz * {}.0, 1.0); }}",
            i + 1
        );
        store.set(&format!("shader{i}"), &source);
    }
    sim.world.insert_resource(store);
    sim
}

fn offscreen(gpu: &Gpu, workers: Option<usize>) -> Offscreen {
    let mut off = Offscreen::new(gpu, 96, 64, 4, repo().join("examples"));
    if let Some(n) = workers {
        off.renderer.set_warm_workers(n);
    }
    off
}

#[test]
fn warm_up_on_one_thread_or_several_makes_the_same_pipelines_and_picture() {
    let Some(gpu) = gpu() else { return };
    let sim = big_scene(6);
    let frame = extract(&sim.world);
    let mut runs = Vec::new();
    for workers in [1, 3] {
        let mut off = offscreen(&gpu, Some(workers));
        off.render(&gpu, &frame, None).unwrap();
        assert!(
            off.renderer.warming().is_none(),
            "the first frame waited for warm-up"
        );
        off.render(&gpu, &frame, None).unwrap();
        assert_eq!(off.late_pipelines(), 0, "{:?}", off.late_pipeline_names());
        runs.push((off.pipelines_made(), off.read_pixels(&gpu).unwrap()));
    }
    assert!(runs[0].0 > 40, "the scene wants many pipelines: {}", runs[0].0);
    assert_eq!(runs[0].0, runs[1].0, "the same pipelines");
    assert!(runs[0].1 == runs[1].1, "the same picture");
}

/// The first frame of the big scene, timed, on one worker and on the default count.
#[test]
#[ignore = "timing; run in release with --ignored --nocapture"]
fn first_frame_of_a_big_scene_timed() {
    let Some(gpu) = gpu() else { return };
    let cores = std::thread::available_parallelism().map_or(1, usize::from);
    let sim = big_scene(24);
    let frame = extract(&sim.world);
    for workers in [Some(1), None, Some(1), None, Some(1), None] {
        let mut off = offscreen(&gpu, workers);
        let before = off.pipelines_made();
        let start = std::time::Instant::now();
        off.render(&gpu, &frame, None).unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.0;
        println!(
            "cores {cores}, workers {}: first frame {ms:.0} ms, {} pipelines ({} at set-up)",
            workers.map_or_else(|| "default".to_string(), |n| n.to_string()),
            off.pipelines_made() - before,
            before
        );
    }
}
