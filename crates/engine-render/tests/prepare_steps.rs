//! A loading frame's prepare under a time budget (decision 0919): a new world's meshes,
//! textures and pipelines come in over several steps, its pipelines built on the loading
//! worker, and once a step leaves nothing the picture is the one a single prepare draws. GPU
//! tests: they skip (pass with a note) when no GPU adapter exists, unless
//! SPROUTYARD_REQUIRE_GPU=1.

use bevy_ecs::entity::Entity;
use engine_core::mesh::{GameMesh, GameMeshes};
use engine_core::scene::SceneId;
use engine_core::shader::{GameShaders, ShaderMaterial};
use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};
use std::time::Duration;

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

const START: &str = r#"{"format": "marionette.scene", "version": 1, "resources": {}, "entities": [
    {"id": 1, "name": "camera", "components": {
    "Camera": {"clear_color": {"r": 0, "g": 0, "b": 0, "a": 1},
      "projection": {"Perspective": {"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}]}"#;

const CAMERA: &str = r#"{"id": 1, "name": "camera", "components": {
    "Camera": {"clear_color": {"r": 0, "g": 0, "b": 0, "a": 1},
      "projection": {"Perspective": {"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}},
    "Transform": {"translation": {"x": 0, "y": 1, "z": 4}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

const CUBE: &str = r#"{"id": 2, "name": "cube", "components": {"Model": {"asset": "primitive:cube"},
    "Material": {"base_color": {"r": 1, "g": 1, "b": 1, "a": 1}, "metallic": 0, "roughness": 0.5},
    "Transform": {"translation": {"x": 0, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

const GROUND: &str = r#"{"id": 3, "name": "ground", "components": {"Model": {"asset": "mesh:ground"},
    "Material": {"base_color": {"r": 0.4, "g": 0.6, "b": 0.3, "a": 1}, "metallic": 0, "roughness": 0.9},
    "Transform": {"translation": {"x": 0, "y": -1, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

const GLASS: &str = r#"{"id": 4, "name": "glass", "components": {"Model": {"asset": "primitive:sphere"},
    "Material": {"base_color": {"r": 0.5, "g": 0.7, "b": 1, "a": 0.5}, "metallic": 0, "roughness": 0.2},
    "Transform": {"translation": {"x": 1.5, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

const TINT: &str = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) { (*s).base_color = vec4<f32>(game.params[0].xyz, 1.0); }";

/// A light first world, and a new one as a scene change lands it: a game shader on a cube, a
/// second stored one, game meshes, a see-through sphere and an image to load.
fn worlds() -> (engine_render::FrameData, engine_render::FrameData) {
    let start = Sim::from_text(START, None, default_registry(), 1).unwrap();
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{}}, "entities": [{CAMERA}, {CUBE}, {GROUND}, {GLASS}]}}"#
    );
    let mut next = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let mut shaders = GameShaders::default();
    shaders.set("tint", TINT);
    shaders.set("glow", &TINT.replace("1.0)", "0.5)"));
    next.world.insert_resource(shaders);
    next.world.insert_resource(engine_core::ready::RenderReady {
        images: vec!["assets/hills.png".into()],
        skinned: false,
    });
    let mut meshes = GameMeshes::default();
    for (i, name) in ["ground", "far", "near"].iter().enumerate() {
        let size = 4.0 + i as f32;
        let grid = GameMesh::grid(16, 16, size, size, |x, z| 0.1 * (x * 3.0).sin() * (z * 2.0).cos());
        meshes.set(name, grid).unwrap();
    }
    next.world.insert_resource(meshes);
    let mut q = next.world.query::<(Entity, &SceneId)>();
    let cube = q.iter(&next.world).find(|(_, s)| s.0 == 2).unwrap().0;
    next.world.entity_mut(cube).insert(ShaderMaterial {
        shader: "tint".into(),
        params: vec![1.0, 0.3, 0.2],
        textures: Vec::new(),
    });
    (extract(&start.world), extract(&next.world))
}

fn offscreen(gpu: &Gpu) -> Offscreen {
    Offscreen::new(gpu, 64, 48, 4, repo().join("examples"))
}

/// Steps until a step leaves nothing; returns how many it took.
fn steps(off: &mut Offscreen, frame: &engine_render::FrameData) -> u32 {
    let mut n = 0;
    loop {
        let (_, left) = off.renderer.prepare_step(frame);
        n += 1;
        if left == 0 && off.models_loading() == 0 {
            return n;
        }
        assert!(n < 100_000, "the steps never ended");
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_new_world_comes_in_over_steps_and_draws_the_picture_one_prepare_draws() {
    let Some(gpu) = gpu() else { return };
    let (start, round) = worlds();
    // In one go, as before: the pipelines the new world needs are made in a frame a player sees.
    let mut once = offscreen(&gpu);
    once.render(&gpu, &start, None).unwrap();
    once.render(&gpu, &round, None).unwrap();
    let want = once.read_pixels(&gpu).unwrap();
    assert!(
        once.late_pipelines() > 0,
        "the round world's pipelines were late in one go"
    );
    // Over steps, under a budget of nothing: one unit a step, pipelines on the worker.
    let mut stepped = offscreen(&gpu);
    stepped.render(&gpu, &start, None).unwrap();
    stepped.renderer.set_step_budget(Duration::ZERO);
    let n = steps(&mut stepped, &round);
    assert!(n > 4, "the work was spread over {n} steps");
    stepped.render(&gpu, &round, None).unwrap();
    assert_eq!(
        stepped.late_pipelines(),
        0,
        "pipelines built under the card are not late"
    );
    assert_eq!(
        stepped.pipelines_made(),
        once.pipelines_made(),
        "the same pipelines"
    );
    let got = stepped.read_pixels(&gpu).unwrap();
    assert!(got == want, "the picture after the steps is the one-go picture");
}

#[test]
fn a_prepare_outside_a_step_finishes_what_a_step_began() {
    let Some(gpu) = gpu() else { return };
    let (start, round) = worlds();
    let mut once = offscreen(&gpu);
    once.render(&gpu, &start, None).unwrap();
    once.render(&gpu, &round, None).unwrap();
    let want = once.read_pixels(&gpu).unwrap();
    let mut cut = offscreen(&gpu);
    cut.render(&gpu, &start, None).unwrap();
    cut.renderer.set_step_budget(Duration::ZERO);
    let (_, left) = cut.renderer.prepare_step(&round);
    assert!(left > 0, "one step leaves work");
    // A plain frame now (a loop that stopped loading): it waits for the worker's pipeline
    // and makes the rest itself.
    cut.render(&gpu, &round, None).unwrap();
    assert!(cut.read_pixels(&gpu).unwrap() == want);
}
