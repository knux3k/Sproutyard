//! Ambient occlusion on screen (REN-4, decisions 0386 and 0387). GPU tests: they skip without
//! a GPU unless SPROUTYARD_REQUIRE_GPU=1. SPROUTYARD_UPDATE_REFERENCES=1 rewrites the
//! reference images.
//!
//! `examples/ambient-occlusion.scene.json` is a room corner with props lit mostly by sky light.
//! The halo and contact tests draw a small test pattern built here and print the numbers the
//! roadmap record quotes.

use engine_core::occlusion::{AmbientOcclusion, OcclusionQuality};
use engine_core::{Sim, default_registry};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{FrameData, Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const SIZE: (u32, u32) = (320, 180);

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

/// The room corner scene, its camera moved to `eye` looking at `target` when given, with `ao`
/// in place of its own setting (`None` removes it).
fn room(view: Option<([f32; 3], [f32; 3])>, ao: Option<AmbientOcclusion>) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/ambient-occlusion.scene.json")).unwrap();
    let mut scene: serde_json::Value = serde_json::from_str(&text).unwrap();
    if let Some((eye, target)) = view {
        let camera = &mut scene["entities"][0]["components"];
        let xyz = |v: [f32; 3]| serde_json::json!({"x": v[0], "y": v[1], "z": v[2]});
        camera["Transform"]["translation"] = xyz(eye);
        camera["LookAt"]["target"] = xyz(target);
    }
    let mut sim = Sim::from_text(&scene.to_string(), None, default_registry(), 1).unwrap();
    sim.run(2);
    match ao {
        Some(a) => sim.world.insert_resource(a),
        None => {
            sim.world.remove_resource::<AmbientOcclusion>();
        }
    }
    sim
}

/// Close and low, at the ball and the crates where they meet the floor.
const CONTACT: ([f32; 3], [f32; 3]) = ([0.9, 0.7, 1.3], [-0.2, 0.2, -0.9]);

/// The scene's own setting.
fn scene_ao() -> AmbientOcclusion {
    let text = std::fs::read_to_string(repo().join("examples/ambient-occlusion.scene.json")).unwrap();
    let sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    *sim.world.get_resource::<AmbientOcclusion>().unwrap()
}

fn draw_sized(gpu: &Gpu, frame: &FrameData, size: (u32, u32), samples: u32) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, size.0, size.1, samples, repo().join("examples"));
    off.render(gpu, frame, None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn draw(gpu: &Gpu, frame: &FrameData) -> Vec<u8> {
    draw_sized(gpu, frame, SIZE, 4)
}

fn check_reference(gpu: &Gpu, name: &str, pixels: &[u8]) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(SIZE.0, SIZE.1, pixels)).unwrap();
        return;
    }
    let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    let d = diff(pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

/// Mean of the red, green and blue values of the pixels where `keep` holds.
fn mean_where(pixels: &[u8], keep: impl Fn(usize) -> bool) -> f64 {
    let (mut sum, mut n) = (0u64, 0u64);
    for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        if keep(i) {
            sum += u64::from(p[0]) + u64::from(p[1]) + u64::from(p[2]);
            n += 3;
        }
    }
    sum as f64 / n.max(1) as f64
}

/// Pixels of `on` at least 4 levels darker than in `off` (mean of red, green and blue).
fn darkened(on: &[u8], off: &[u8]) -> usize {
    on.as_chunks::<4>()
        .0
        .iter()
        .zip(off.as_chunks::<4>().0)
        .filter(|(a, b)| {
            let sum = |p: &[u8; 4]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
            sum(a) + 12 <= sum(b)
        })
        .count()
}

/// The room corner and the contact under props, each with a reference image; occlusion
/// makes both darker than without it.
#[test]
fn room_corner_and_contact_match_their_references() {
    let Some(gpu) = gpu() else { return };
    for (name, view) in [("ao-room-corner", None), ("ao-contact", Some(CONTACT))] {
        let on = room(view, Some(scene_ao()));
        let pixels = draw(&gpu, &extract(&on.world));
        let off = draw(&gpu, &extract(&room(view, None).world));
        let dark = darkened(&pixels, &off);
        eprintln!("{name}: {dark} pixels darker by 4 levels or more with occlusion");
        assert!(
            dark > (SIZE.0 * SIZE.1 / 20) as usize,
            "{name}: occlusion changes little"
        );
        check_reference(&gpu, name, &pixels);
    }
}

/// Without the resource and with `intensity` 0 the pixels are the same, and the same at 1x.
#[test]
fn off_and_neutral_draw_the_same_pixels() {
    let Some(gpu) = gpu() else { return };
    let neutral = AmbientOcclusion {
        intensity: 0.0,
        ..Default::default()
    };
    for samples in [1, 4] {
        let off = draw_sized(&gpu, &extract(&room(None, None).world), SIZE, samples);
        let zero = draw_sized(&gpu, &extract(&room(None, Some(neutral)).world), SIZE, samples);
        assert!(off == zero, "{samples}x: intensity 0 changes pixels");
    }
}

/// A test pattern lit by flat ambient light only (every surface its own flat colour without
/// occlusion): a floor, a block standing on it and, 4 m behind, a wall that does not reach
/// the floor. Seen from 5 m, a little above.
fn pattern(ao: Option<AmbientOcclusion>) -> Sim {
    let surface = |id: u32, name: &str, rgb: [f32; 3], at: [f32; 3], size: [f32; 3]| {
        format!(
            r#"{{"id": {id}, "name": "{name}", "components": {{
            "Material": {{"base_color": {{"r": {}, "g": {}, "b": {}, "a": 1}}, "metallic": 0.0, "roughness": 1.0}},
            "Model": {{"asset": "primitive:cube"}},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": {}}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
                          "scale": {{"x": {}, "y": {}, "z": {}}}}}}}}}"#,
            rgb[0], rgb[1], rgb[2], at[0], at[1], at[2], size[0], size[1], size[2]
        )
    };
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{"AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 1.0}}}},
        "entities": [
        {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0.2, "g": 0.2, "b": 0.2, "a": 1.0}},
                       "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 40.0, "near": 0.1}}}}}},
            "LookAt": {{"target": {{"x": 0, "y": 0.8, "z": -1}}, "up": {{"x": 0, "y": 1, "z": 0}}}},
            "Transform": {{"translation": {{"x": 0.0, "y": 1.6, "z": 5.0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}},
                          "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
        {}, {}, {}]}}"#,
        surface(2, "floor", [0.5, 0.5, 0.5], [0.0, -0.05, -1.0], [8.0, 0.1, 8.0]),
        surface(3, "block", [0.8, 0.3, 0.3], [0.0, 0.6, 0.0], [1.0, 1.2, 1.0]),
        surface(4, "wall", [0.3, 0.3, 0.8], [0.0, 3.0, -4.0], [8.0, 4.0, 0.1]),
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(2);
    if let Some(a) = ao {
        sim.world.insert_resource(a);
    }
    sim
}

/// The flat colour each pattern surface has without occlusion (sRGB levels of the drawn
/// image), found from the image itself: the colour of a pixel known to show it.
fn level(pixels: &[u8], x: u32, y: u32) -> [u8; 3] {
    let i = ((y * SIZE.0 + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

/// No halos: the wall behind the block keeps its colour everywhere, right up to the block's
/// silhouette, at every quality. The floor around the block's foot darkens (contact).
#[test]
fn no_halos_on_a_test_pattern() {
    let Some(gpu) = gpu() else { return };
    let off = draw(&gpu, &extract(&pattern(None).world));
    // Wall: top centre of the image; floor: bottom centre.
    let wall = level(&off, SIZE.0 / 2, 8);
    let floor = level(&off, SIZE.0 / 2, SIZE.1 - 6);
    assert!(wall != floor, "the pattern shows wall and floor");
    let is = |px: &[u8], i: usize, c: [u8; 3]| px[i * 4..i * 4 + 3] == c;
    for quality in [
        OcclusionQuality::Low,
        OcclusionQuality::Medium,
        OcclusionQuality::High,
    ] {
        let ao = AmbientOcclusion {
            radius: 0.5,
            intensity: 1.5,
            quality,
        };
        let on = draw(&gpu, &extract(&pattern(Some(ao)).world));
        // Every pixel that is wall without occlusion is the same wall colour with it (within
        // one level for rounding).
        let mut worst = 0u8;
        let mut wall_pixels = 0;
        for i in 0..(SIZE.0 * SIZE.1) as usize {
            if is(&off, i, wall) {
                wall_pixels += 1;
                for c in 0..3 {
                    worst = worst.max(off[i * 4 + c].abs_diff(on[i * 4 + c]));
                }
            }
        }
        // The floor: open floor far from the block keeps its colour; floor near the block's
        // foot gets darker.
        let foot_y = (0..SIZE.1)
            .rev()
            .find(|&y| level(&off, SIZE.0 / 2, y) != floor)
            .unwrap();
        let near = mean_where(&on, |i| {
            let (x, y) = ((i as u32) % SIZE.0, (i as u32) / SIZE.0);
            is(&off, i, floor) && y > foot_y && y <= foot_y + 4 && x.abs_diff(SIZE.0 / 2) < 20
        });
        let open = mean_where(&on, |i| {
            let x = (i as u32) % SIZE.0;
            is(&off, i, floor) && (i as u32) / SIZE.0 > SIZE.1 - 10 && x < 30
        });
        let flat = f64::from(floor.iter().map(|&v| u32::from(v)).sum::<u32>()) / 3.0;
        eprintln!(
            "{quality:?}: wall pixels {wall_pixels}, largest change on the wall {worst}; floor level {flat:.1}, at the foot {near:.1}, open {open:.1}"
        );
        assert!(wall_pixels > 5000, "the wall shows");
        assert!(worst <= 1, "{quality:?}: a halo on the wall (change {worst})");
        assert!((open - flat).abs() < 1.5, "{quality:?}: open floor darkened");
        assert!(near < flat - 8.0, "{quality:?}: no contact at the block's foot");
    }
}

/// Two eyes (each its own pass while occlusion is on) and render scale draw with occlusion.
#[test]
fn works_in_stereo_with_render_scale_and_at_1x() {
    let Some(gpu) = gpu() else { return };
    let frame = extract(&room(None, Some(AmbientOcclusion::default())).world);
    let plain = extract(&room(None, None).world);
    for samples in [1, 4] {
        let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, samples, repo().join("examples"));
        // One-pass stereo where the device has it: occlusion makes it step aside.
        off.set_single_pass_stereo(&gpu, true);
        let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        assert_eq!(stats.views, 2, "{samples}x: each eye in its own pass");
        let eye = off.read_pixels(&gpu).unwrap();
        off.render_eyes(&gpu, &plain, None, 2, 0.064).unwrap();
        let eye_plain = off.read_pixels(&gpu).unwrap();
        let dark = darkened(&eye, &eye_plain);
        assert!(
            dark > (SIZE.0 * SIZE.1 / 20) as usize,
            "{samples}x: the eye has no occlusion ({dark})"
        );
        let one = draw_sized(&gpu, &frame, SIZE, samples);
        let mut scaled = frame.clone();
        scaled.scale = Some(engine_render::scale::ScaleSettings {
            scale: 0.75,
            sharpness: 0.0,
            foveation: 0.0,
        });
        let small = draw_sized(&gpu, &scaled, SIZE, samples);
        let d = diff(&small, &one, REFERENCE_THRESHOLD);
        eprintln!("{samples}x render scale 0.75 vs native: {d:?}");
        assert!(d.mean < 12.0, "{samples}x: {d:?}");
    }
}

/// The contact view with `source` as the floor's game shader.
fn shaded_floor(source: &str, ao: Option<AmbientOcclusion>) -> Sim {
    let mut sim = room(Some(CONTACT), ao);
    sim.world
        .get_resource_or_insert_with(engine_core::shader::GameShaders::default)
        .set("ground", source);
    let floor = sim
        .world
        .query::<(bevy_ecs::entity::Entity, &engine_core::spatial::Model)>()
        .iter(&sim.world)
        .find(|(_, m)| m.asset == "primitive:plane")
        .map(|(e, _)| e)
        .unwrap();
    sim.world
        .entity_mut(floor)
        .insert(engine_core::shader::ShaderMaterial {
            shader: "ground".into(),
            ..Default::default()
        });
    sim
}

/// A `vertex` function marked `// @still` (decision 0955) keeps the ground's contact shade: the
/// picture is the one the same colours make in `surface`. Without the line the ground is left
/// out of the depth pass, as before; and one that says it and moves the ground does not move it.
#[test]
fn a_still_vertex_function_keeps_contact_shade() {
    let Some(gpu) = gpu() else { return };
    const PAINT: &str = "(*v).base_color = vec4<f32>(0.6, 0.5, 0.3, 1.0);";
    let surface = "fn surface(s: ptr<function, Surface>, i: SurfaceIn) {
        (*s).base_color = vec4<f32>(0.6, 0.5, 0.3, 1.0);
    }";
    let vertex = |head: &str, more: &str| {
        format!("{head}\nfn vertex(v: ptr<function, Vertex>) {{ {PAINT} {more} }}\n")
    };
    let still = vertex("// @still", "");
    let shot = |src: &str, ao| draw(&gpu, &extract(&shaded_floor(src, ao).world));
    let on = Some(scene_ao());
    let (in_surface, bare) = (shot(surface, on), shot(surface, None));
    let kept = shot(&still, on);
    let unmarked = shot(&vertex("", ""), on);
    if let Ok(dir) = std::env::var("STILL_SHOTS") {
        for (name, px) in [("still", &kept), ("unmarked", &unmarked)] {
            std::fs::write(format!("{dir}/{name}.png"), encode_png(SIZE.0, SIZE.1, px)).unwrap();
        }
    }
    let shade = [&in_surface, &kept, &unmarked].map(|px| darkened(px, &bare));
    let d = diff(&kept, &in_surface, REFERENCE_THRESHOLD);
    eprintln!("pixels shaded, in surface, still, unmarked: {shade:?}; still against surface {d:?}");
    assert!(d.max <= 1, "the still floor differs: {d:?}");
    assert!(
        shade[2] + 1000 < shade[1],
        "the unmarked floor is left out: {shade:?}"
    );
    // Both eyes, and a shader that breaks its word: put back where the depth pass drew it.
    let moved = shot(&vertex("// @still", "(*v).position.y += 0.3;"), on);
    assert!(moved == kept, "a still shader moved the floor");
    let eye = |src: &str| {
        let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, 4, repo().join("examples"));
        off.render_eyes(&gpu, &extract(&shaded_floor(src, on).world), None, 2, 0.064)
            .unwrap();
        off.read_pixels(&gpu).unwrap()
    };
    let d = diff(&eye(&still), &eye(surface), REFERENCE_THRESHOLD);
    assert!(d.max <= 1, "in an eye: {d:?}");
}
