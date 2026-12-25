//! Pipeline warm-up (FRM-2, decision 0412): a scene makes its pipelines during its first
//! frame and none after (stored game shaders too, decision 0722; what `RenderReady` lists,
//! decision 0724); a pipeline made in play is
//! counted; models decoded in the background
//! upload under a time budget. GPU tests: they skip (pass with a note) when no GPU adapter
//! exists, unless SPROUTYARD_REQUIRE_GPU=1.

use bevy_ecs::entity::Entity;
use engine_core::scene::SceneId;
use engine_core::shader::{GameShaders, ShaderMaterial};
use engine_core::spatial::{Material, ParticleEmitter};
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

/// An offscreen renderer as the window loop runs it: models first needed after the first
/// frame decode in the background (decision 0068).
fn offscreen(gpu: &Gpu) -> Offscreen {
    let mut off = Offscreen::new(gpu, 64, 48, 4, repo().join("examples"));
    off.set_streaming(true);
    off
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, s)| s.0 == id).unwrap().0
}

const CAMERA: &str = r#"{"id": 1, "name": "camera", "components": {
    "Camera": {"clear_color": {"r": 0, "g": 0, "b": 0, "a": 1},
      "projection": {"Perspective": {"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}},
    "Transform": {"translation": {"x": 0, "y": 0, "z": 4}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

fn scene(entities: &[&str]) -> Sim {
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{}}, "entities": [{CAMERA}, {}]}}"#,
        entities.join(", ")
    );
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

const CUBE: &str = r#"{"id": 2, "name": "cube", "components": {"Model": {"asset": "primitive:cube"},
    "Material": {"base_color": {"r": 1, "g": 1, "b": 1, "a": 1}, "metallic": 0, "roughness": 0.5},
    "Transform": {"translation": {"x": 0, "y": 0, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

const EMITTER: &str = r#"{"id": 3, "name": "smoke", "components": {
    "ParticleEmitter": {"rate": 30, "lifetime": 1.0, "speed": 1.0, "spread_degrees": 10.0,
      "radius": 0.0, "gravity": 0.0, "start_size": 0.3, "end_size": 0.3,
      "start_color": {"r": 1, "g": 1, "b": 1, "a": 1}, "end_color": {"r": 1, "g": 1, "b": 1, "a": 0},
      "image": "builtin:circle", "blend": "Alpha", "seed": 7},
    "Transform": {"translation": {"x": 0, "y": -1, "z": 0}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 1, "y": 1, "z": 1}}}}"#;

#[test]
fn the_showcase_scene_makes_no_pipeline_after_its_first_frame() {
    let Some(gpu) = gpu() else { return };
    let text = std::fs::read_to_string(repo().join("examples/showcase.scene.json")).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let mut plain = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    let mut off = offscreen(&gpu);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let first = off.pipelines_made();
    assert!(first > 0, "the first frame made the scene's pipelines");
    for _ in 0..240 {
        sim.step();
        off.render(&gpu, &extract(&sim.world), None).unwrap();
    }
    assert_eq!(
        off.late_pipelines(),
        0,
        "{} pipelines made after the first frame",
        off.late_pipelines()
    );
    assert_eq!(off.pipelines_made(), first);
    // Drawing is presentation: the state hash is the same as a run that never drew.
    plain.run(240);
    assert_eq!(sim.state_hash(), plain.state_hash());
}

#[test]
fn a_material_turning_see_through_in_play_needs_no_new_pipeline() {
    let Some(gpu) = gpu() else { return };
    let mut sim = scene(&[CUBE]);
    let mut off = offscreen(&gpu);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let cube = entity(&mut sim, 2);
    // Fades out: the blended variant of the cube's sidedness was made ahead.
    sim.world.get_mut::<Material>(cube).unwrap().base_color.a = 0.5;
    sim.step();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert_eq!(off.late_pipelines(), 0);
}

#[test]
fn depth_of_field_or_a_tone_curve_warms_the_hdr_variants_too() {
    let Some(gpu) = gpu() else { return };
    // Either sends the world through the HDR target with no bloom (decision 0886).
    for hdr in ["depth_of_field", "tone_curve"] {
        let mut sim = scene(&[CUBE]);
        if hdr == "depth_of_field" {
            sim.world
                .insert_resource(engine_core::depth_of_field::DepthOfField::default());
        } else {
            sim.world
                .insert_resource(engine_core::spatial::ToneMapping { exposure: 1.0 });
            sim.world.insert_resource(engine_core::spatial::ToneCurve {
                kind: engine_core::spatial::ToneCurveKind::Neutral,
            });
        }
        let mut off = offscreen(&gpu);
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        let cube = entity(&mut sim, 2);
        sim.world.get_mut::<Material>(cube).unwrap().base_color.a = 0.5;
        sim.step();
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        assert_eq!(off.late_pipelines(), 0, "{hdr}: {:?}", off.late_pipeline_names());
    }
}

#[test]
fn a_pipeline_made_in_play_is_counted_and_warm_up_avoids_it() {
    let Some(gpu) = gpu() else { return };
    // The emitter's component, taken from a scene that has it.
    let mut source = scene(&[EMITTER]);
    let smoke = entity(&mut source, 3);
    let emitter = source.world.get::<ParticleEmitter>(smoke).unwrap().clone();

    // An emitter that appears in play needs a particle pipeline nobody foresaw: counted.
    let mut sim = scene(&[CUBE]);
    let mut off = offscreen(&gpu);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let cube = entity(&mut sim, 2);
    sim.world.entity_mut(cube).insert(emitter.clone());
    sim.step();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert_eq!(
        off.late_pipelines(),
        1,
        "the alpha particle pipeline was made in play"
    );

    // The same frame after `warm_up` (a loading pause) makes nothing late.
    let mut sim = scene(&[CUBE]);
    let mut off = offscreen(&gpu);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let cube = entity(&mut sim, 2);
    sim.world.entity_mut(cube).insert(emitter);
    sim.step();
    let frame = extract(&sim.world);
    assert!(off.warm_up(&frame).is_empty());
    off.render(&gpu, &frame, None).unwrap();
    assert_eq!(off.late_pipelines(), 0);
}

const TINT: &str = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) { (*s).base_color = vec4<f32>(game.params[0].xyz, 1.0); }";

#[test]
fn a_stored_game_shader_first_drawn_in_play_needs_no_new_pipeline() {
    let Some(gpu) = gpu() else { return };
    // Two stored shaders; the first frame draws with neither (decision 0722).
    let mut sim = scene(&[CUBE]);
    let mut shaders = GameShaders::default();
    shaders.set("tint", TINT);
    shaders.set("glow", &TINT.replace("1.0)", "0.5)"));
    sim.world.insert_resource(shaders);
    let mut off = offscreen(&gpu);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    // The cube takes one of them in play.
    let cube = entity(&mut sim, 2);
    sim.world.entity_mut(cube).insert(ShaderMaterial {
        shader: "glow".into(),
        params: vec![1.0, 0.0, 0.0],
        textures: Vec::new(),
    });
    sim.step();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert_eq!(
        off.late_pipelines(),
        0,
        "the shader was compiled when first drawn"
    );
    // A shader stored in play is built once, when the store changes, not when drawn later.
    sim.world.resource_mut::<GameShaders>().set("late", TINT);
    sim.step();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let after_store = off.late_pipelines();
    assert!(after_store > 0, "the new shader was built when stored");
    // Each late pipeline is named: its label first.
    let names = off.late_pipeline_names();
    assert_eq!(names.len(), after_store as usize, "{names:?}");
    assert!(names.iter().all(|n| n.starts_with("game shader")), "{names:?}");
    sim.world.get_mut::<ShaderMaterial>(cube).unwrap().shader = "late".into();
    sim.step();
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert_eq!(off.late_pipelines(), after_store, "nothing more when first drawn");
}

#[test]
fn models_decoded_in_the_background_upload_one_per_frame_under_a_zero_budget() {
    let Some(gpu) = gpu() else { return };
    let cubes: Vec<String> = (2..5)
        .map(|id| CUBE.replace(r#""id": 2"#, &format!(r#""id": {id}"#)))
        .collect();
    let mut sim = scene(&cubes.iter().map(String::as_str).collect::<Vec<_>>());
    let mut off = offscreen(&gpu);
    off.renderer.set_upload_budget(std::time::Duration::ZERO);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    let before = off.cached_assets();
    // Three models first needed in play: they decode on the loader thread.
    let models = ["assets/gem.glb", "assets/glass.glb", "assets/fence.glb"];
    for (id, asset) in (2..5).zip(models) {
        let e = entity(&mut sim, id);
        sim.world.get_mut::<engine_core::spatial::Model>(e).unwrap().asset = asset.into();
    }
    let frame = extract(&sim.world);
    let mut seen = before;
    for _ in 0..2000 {
        assert!(off.renderer.prepare(&frame).is_empty());
        let now = off.cached_assets();
        assert!(now <= seen + 1, "{} models uploaded in one frame", now - seen);
        seen = now;
        if seen == before + models.len() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(2));
    }
    assert_eq!(seen, before + models.len(), "every model arrived");
    assert_eq!(off.renderer.models_loading(), 0);
}

/// Every pipeline goes through the counting maker, or the late count misses it.
#[test]
fn every_render_pipeline_is_made_through_the_counting_maker() {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().filter_map(Result::ok) {
            let p = e.path();
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs") {
                out.push(p);
            }
        }
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    walk(&src, &mut files);
    let outside: Vec<_> = files
        .iter()
        .filter(|p| !p.ends_with("pipeline_maker.rs"))
        .filter(|p| {
            let text = std::fs::read_to_string(p).unwrap();
            text.contains(".create_render_pipeline(") || text.contains(".create_compute_pipeline(")
        })
        .collect();
    assert!(
        outside.is_empty(),
        "make pipelines with `PipelineMaker::render`: {outside:?}"
    );
}

const LABEL: &str = r#"{"id": 4, "name": "label", "components": {
    "UiNode": {"anchor": "TopLeft", "layer": 1, "offset": {"x": 2.0, "y": 2.0}, "size": {"x": 60.0, "y": 16.0}}}}"#;

const TEXT: &str = r#"{"id": 5, "name": "source", "components": {
    "UiNode": {"anchor": "TopLeft", "layer": 1, "offset": {"x": 2.0, "y": 2.0}, "size": {"x": 60.0, "y": 16.0}},
    "UiText": {"color": {"a": 1.0, "b": 1.0, "g": 1.0, "r": 1.0}, "size": 14.0, "text": "Assembler"},
    "UiTextStyle": {"font": "builtin:mono", "align": "Left", "wrap": false, "line_height": 1.0,
      "outline": {"width": 0.0, "color": {"r": 0, "g": 0, "b": 0, "a": 0}},
      "shadow": {"offset": {"x": 0, "y": 0}, "color": {"r": 0, "g": 0, "b": 0, "a": 0}}}}}"#;

/// Decision 0713: text in a font first drawn in play loads the font in that frame (counted);
/// a scene that names the font in `UiFontsReady` loads it with its first frame instead.
#[test]
fn a_font_first_drawn_in_play_is_counted_and_fonts_ready_avoids_it() {
    use engine_core::ui::{UiFontsReady, UiText, UiTextStyle};
    let Some(gpu) = gpu() else { return };
    let mut source = scene(&[TEXT]);
    let s = entity(&mut source, 5);
    let text = source.world.get::<UiText>(s).unwrap().clone();
    let style = source.world.get::<UiTextStyle>(s).unwrap().clone();

    for ready in [false, true] {
        let mut sim = scene(&[CUBE, LABEL]);
        if ready {
            sim.world.insert_resource(UiFontsReady {
                fonts: vec!["builtin:mono".into()],
            });
        }
        let mut off = offscreen(&gpu);
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        let label = entity(&mut sim, 4);
        sim.world.entity_mut(label).insert((text.clone(), style.clone()));
        sim.step();
        off.render(&gpu, &extract(&sim.world), None).unwrap();
        if ready {
            assert_eq!(off.late_fonts(), 0, "made ready with the first frame");
        } else {
            assert!(off.late_fonts() >= 2, "the face and its block loaded in play");
        }
        assert_eq!(off.late_pipelines(), 0);
    }
}

/// `RenderReady` (decision 0724): a listed image is loaded with the first frame, and a skinned
/// game mesh first drawn in play needs no new pipeline.
#[test]
fn render_ready_loads_images_and_skinned_pipelines_with_the_first_frame() {
    let Some(gpu) = gpu() else { return };
    let mut sim = scene(&[CUBE]);
    sim.world.insert_resource(engine_core::ready::RenderReady {
        images: vec!["assets/hills.png".into()],
        skinned: true,
    });
    let mut off = offscreen(&gpu);
    off.render(&gpu, &extract(&sim.world), None).unwrap();
    assert!(
        off.renderer.has_image("assets/hills.png"),
        "loaded before it is drawn"
    );

    let mut strip = engine_core::mesh::GameMesh::grid(2, 2, 1.0, 1.0, |_, _| 0.0);
    strip.joints = vec![[0, 0, 0, 0]; strip.positions.len()];
    strip.weights = vec![[1.0, 0.0, 0.0, 0.0]; strip.positions.len()];
    sim.world
        .get_resource_or_insert_with(engine_core::mesh::GameMeshes::default)
        .set("strip", strip)
        .unwrap();
    sim.step();
    let mut frame = extract(&sim.world);
    frame.bulk.push(engine_core::spatial::BulkDraw {
        asset: "mesh:strip".into(),
        transforms: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]],
        palettes: vec![[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0]],
        ..Default::default()
    });
    off.render(&gpu, &frame, None).unwrap();
    assert_eq!(off.late_pipelines(), 0, "{:?}", off.late_pipeline_names());
}
