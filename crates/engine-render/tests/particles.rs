//! GPU tests of particles (decision 0282). They skip (pass with a note) when no GPU adapter
//! exists, unless SPROUTYARD_REQUIRE_GPU=1.

use engine_core::{Sim, default_registry};
use engine_render::{Gpu, Offscreen, RenderStats, extract};
use std::path::{Path, PathBuf};

const W: u32 = 96;
const H: u32 = 96;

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

fn render(gpu: &Gpu, sim: &Sim) -> (Vec<u8>, RenderStats) {
    let mut off = Offscreen::new(gpu, W, H, 4, repo().join("examples"));
    let stats = off.render(gpu, &extract(&sim.world), None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
}

fn example(ticks: u64) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/particles.scene.json")).unwrap();
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(ticks);
    sim
}

/// A camera 4 m in front of the origin, black background, and an additive emitter at the
/// origin shooting up with `rate` particles per second.
fn one_emitter(rate: f32) -> Sim {
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{}},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 4}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "emitter", "components": {{
            "ParticleEmitter": {{"rate": {rate}, "lifetime": 1.0, "speed": 1.0, "spread_degrees": 10.0,
              "radius": 0.0, "gravity": 0.0, "start_size": 0.3, "end_size": 0.3,
              "start_color": {{"r": 1, "g": 0.5, "b": 0.2, "a": 1}}, "end_color": {{"r": 1, "g": 0.5, "b": 0.2, "a": 1}},
              "image": "builtin:white", "blend": "Additive", "seed": 7}},
            "Transform": {{"translation": {{"x": 0, "y": -1, "z": 0}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}
        ]}}"#
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(90);
    sim
}

/// Brightness summed over a column band (x in `x0..x1`) of the image.
fn band(pixels: &[u8], x0: u32, x1: u32) -> u64 {
    let mut sum = 0u64;
    for y in 0..H {
        for x in x0..x1 {
            let i = ((y * W + x) * 4) as usize;
            sum += pixels[i] as u64 + pixels[i + 1] as u64 + pixels[i + 2] as u64;
        }
    }
    sum
}

/// Particles depend on game time only: the same tick gives the same picture from two fresh
/// runs, the next tick moves them, and drawing them changes no simulation state.
#[test]
fn particles_are_a_pure_function_of_game_time() {
    let Some(gpu) = gpu() else { return };
    let mut a = example(120);
    let before = a.state_hash();
    let (first, _) = render(&gpu, &a);
    assert_eq!(a.state_hash(), before);
    let (again, _) = render(&gpu, &example(120));
    assert!(first == again, "same tick, different particles");
    let (next, _) = render(&gpu, &example(121));
    assert!(first != next, "particles did not move between ticks");
}

/// The CPU cost is one draw per emitter, whatever the particle count.
#[test]
fn one_draw_per_emitter_whatever_the_rate() {
    let Some(gpu) = gpu() else { return };
    let (_, few) = render(&gpu, &one_emitter(10.0));
    let (_, many) = render(&gpu, &one_emitter(20_000.0));
    let (_, none) = render(&gpu, &one_emitter(0.0));
    assert_eq!(few.draw_calls, many.draw_calls);
    assert_eq!(few.draw_calls, none.draw_calls + 1);
}

/// They are drawn where the emitter is and in its direction, and nothing at a rate of 0.
#[test]
fn particles_draw_along_the_emitter() {
    let Some(gpu) = gpu() else { return };
    let (lit, _) = render(&gpu, &one_emitter(200.0));
    let (dark, _) = render(&gpu, &one_emitter(0.0));
    assert_eq!(band(&dark, 0, W), 0, "nothing drawn without particles");
    let middle = band(&lit, W / 2 - 8, W / 2 + 8);
    let sides = band(&lit, 0, 16) + band(&lit, W - 16, W);
    assert!(middle > 1000, "particles visible above the emitter: {middle}");
    assert!(
        sides * 20 < middle,
        "particles stay in their narrow cone: sides {sides}, middle {middle}"
    );
}

// --- Optional parts (REN-13) ---

/// A camera at `(cam_x, 0, 4)` facing -Z, black background, and one emitter at
/// `(x, y, 0)` turned by the quaternion `rot`, with `emitter` fields over the defaults and
/// `extra` more components (a JSON fragment that starts with a comma, or empty).
fn custom(emitter: &str, extra: &str, at: (f32, f32), rot: [f32; 4], cam_x: f32, ticks: u64) -> Sim {
    let mut fields = serde_json::json!({"rate": 200.0, "lifetime": 1.0, "speed": 1.0, "spread_degrees": 10.0,
        "radius": 0.0, "gravity": 0.0, "start_size": 0.15, "end_size": 0.15,
        "start_color": {"r": 1, "g": 1, "b": 1, "a": 1}, "end_color": {"r": 1, "g": 1, "b": 1, "a": 1},
        "image": "builtin:white", "blend": "Additive", "seed": 7});
    let over: serde_json::Value = serde_json::from_str(emitter).unwrap();
    for (k, v) in over.as_object().unwrap() {
        fields[k] = v.clone();
    }
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {{}},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": {cam_x}, "y": 0, "z": 4}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "emitter", "components": {{
            "ParticleEmitter": {fields}{extra},
            "Transform": {{"translation": {{"x": {}, "y": {}, "z": 0}}, "rotation": {{"x": {}, "y": {}, "z": {}, "w": {}}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}
        ]}}"#,
        at.0, at.1, rot[0], rot[1], rot[2], rot[3]
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(ticks);
    sim
}

const NO_TURN: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Lit pixels (any channel above 8).
fn lit_pixels(pixels: &[u8]) -> Vec<bool> {
    pixels.chunks(4).map(|p| p[0].max(p[1]).max(p[2]) > 8).collect()
}

/// Thinning keeps a fixed subset: every particle drawn at a smaller share is drawn, in the
/// same place, at a larger one, and fewer pixels are lit (item 24 of the plan, decision 0404).
#[test]
fn thinning_never_moves_a_kept_particle() {
    let Some(gpu) = gpu() else { return };
    let base =
        r#"{"rate": 40.0, "speed": 2.0, "spread_degrees": 60.0, "start_size": 0.05, "end_size": 0.05}"#;
    let shot = |share: f32| {
        let extra = format!(r#", "ParticleDensity": {{"share": {share}}}"#);
        lit_pixels(&render(&gpu, &custom(base, &extra, (0.0, -1.0), NO_TURN, 0.0, 90)).0)
    };
    let (some, more, all) = (shot(0.3), shot(0.7), shot(1.0));
    let count = |v: &[bool]| v.iter().filter(|b| **b).count();
    assert!(count(&some) > 0 && count(&some) < count(&more) && count(&more) < count(&all));
    for (i, s) in some.iter().enumerate() {
        assert!(!s || more[i], "a particle kept at 0.3 is not at 0.7 (pixel {i})");
    }
    assert_eq!(count(&shot(0.0)), 0);
}

/// A burst draws nothing before its tick, then appears at its offset, and an emitter with a
/// rate of 0 still draws it.
#[test]
fn bursts_start_at_their_tick_and_offset() {
    let Some(gpu) = gpu() else { return };
    let emitter = r#"{"rate": 0.0, "speed": 0.5, "spread_degrees": 180.0}"#;
    let extra = r#", "ParticleBursts": {"bursts": [{"tick": 60, "count": 200, "offset": {"x": 1.2, "y": 0, "z": 0}}]}"#;
    let (before, _) = render(&gpu, &custom(emitter, extra, (0.0, 0.0), NO_TURN, 0.0, 59));
    assert_eq!(band(&before, 0, W), 0, "nothing before the burst's tick");
    let (after, _) = render(&gpu, &custom(emitter, extra, (0.0, 0.0), NO_TURN, 0.0, 75));
    let right = band(&after, W / 2 + 8, W);
    let left = band(&after, 0, W / 2 - 8);
    assert!(
        right > 1000 && left * 10 < right,
        "burst at its offset: left {left}, right {right}"
    );
    let (gone, _) = render(&gpu, &custom(emitter, extra, (0.0, 0.0), NO_TURN, 0.0, 130));
    assert_eq!(band(&gone, 0, W), 0, "the burst ends when its particles die");
}

/// Gravity along the emitter: an emitter turned so its -Y points at world +X drops its
/// particles to the right; without the flag they fall down the screen.
#[test]
fn gravity_follows_the_emitter_axis() {
    let Some(gpu) = gpu() else { return };
    let emitter = r#"{"rate": 100.0, "speed": 0.0, "gravity": 4.0, "lifetime": 1.0}"#;
    // 90 degrees about Z: +Y becomes -X, so -Y is +X.
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let turn = [0.0, 0.0, s, s];
    let motion = |along: bool| {
        format!(
            r#", "ParticleMotion": {{"drag": 0.0, "noise": 0.0, "noise_frequency": 0.0, "gravity_along_emitter": {along}}}"#
        )
    };
    let (own, _) = render(&gpu, &custom(emitter, &motion(true), (-1.0, 0.0), turn, 0.0, 90));
    let (world, _) = render(&gpu, &custom(emitter, &motion(false), (-1.0, 0.0), turn, 0.0, 90));
    let right = |p: &[u8]| band(p, W / 2, W);
    assert!(right(&own) > 4 * right(&world).max(1), "own axis pulls toward +X");
}

/// A wrapping box keeps its field still in the world: moving the box and the camera by a
/// whole box width shows the same picture.
#[test]
fn a_wrapping_box_keeps_the_field_still_in_the_world() {
    let Some(gpu) = gpu() else { return };
    let emitter = r#"{"rate": 400.0, "speed": 0.0, "gravity": 1.0, "lifetime": 4.0, "start_size": 0.08, "end_size": 0.08}"#;
    let extra = r#", "ParticleShape": {"kind": "Box", "size": {"x": 1.0, "y": 1.0, "z": 1.0}, "wrap": true}"#;
    let (here, _) = render(&gpu, &custom(emitter, extra, (0.0, 0.0), NO_TURN, 0.0, 120));
    let (moved, _) = render(&gpu, &custom(emitter, extra, (2.0, 0.0), NO_TURN, 2.0, 120));
    assert!(band(&here, 0, W) > 1000);
    let differ = here
        .iter()
        .zip(&moved)
        .filter(|(a, b)| a.abs_diff(**b) > 24)
        .count();
    assert!(differ < here.len() / 100, "{differ} channels differ");
}

/// Emitters and lights from frame hooks are drawn but are not world state: the state hash
/// and the scene's entities are the same with and without them (decision 0407).
#[test]
fn view_only_emitters_and_lights_stay_out_of_the_state() {
    use engine_core::particles::{
        LightDrawHooks, ParticleDrawHooks, ParticleParts, ViewLight, ViewParticles,
    };
    let Some(gpu) = gpu() else { return };
    fn hook(
        world: &bevy_ecs::world::World,
        _: &engine_core::spatial::QuadContext,
        out: &mut Vec<ViewParticles>,
    ) {
        let Some(e) = world
            .iter_entities()
            .find_map(|e| e.get::<engine_core::spatial::ParticleEmitter>().cloned())
        else {
            return;
        };
        out.push(ViewParticles {
            world: glam::Mat4::from_translation(glam::Vec3::new(1.2, -1.0, 0.0)).to_cols_array_2d(),
            emitter: engine_core::spatial::ParticleEmitter { rate: 200.0, ..e },
            parts: ParticleParts::default(),
        });
    }
    fn lamp(_: &bevy_ecs::world::World, _: &engine_core::spatial::QuadContext, out: &mut Vec<ViewLight>) {
        out.push(ViewLight {
            position: [0.0, 0.0, 1.0],
            radiance: [5.0, 5.0, 5.0],
            range: 3.0,
            spot: None,
        });
    }
    let mut plain = custom(r#"{"rate": 0.0}"#, "", (0.0, -1.0), NO_TURN, 0.0, 30);
    let mut hooked = custom(r#"{"rate": 0.0}"#, "", (0.0, -1.0), NO_TURN, 0.0, 0);
    ParticleDrawHooks::add(&mut hooked.world, hook);
    LightDrawHooks::add(&mut hooked.world, lamp);
    hooked.run(30);
    assert_eq!(plain.state_hash(), hooked.state_hash());
    let frame = extract(&hooked.world);
    assert_eq!(frame.particles.len(), 2);
    assert_eq!(frame.local_lights.len(), 1);
    let (pixels, _) = render(&gpu, &hooked);
    assert!(band(&pixels, W / 2 + 8, W) > 1000, "the hook's emitter is drawn");
}

/// Every optional part draws, and the same tick gives the same picture.
#[test]
fn every_part_draws_and_repeats() {
    let Some(gpu) = gpu() else { return };
    let parts = [
        r#", "ParticleShape": {"kind": "Sphere", "size": {"x": 0.3, "y": 0, "z": 0}, "wrap": false}"#,
        r#", "ParticleShape": {"kind": "Ring", "size": {"x": 0.6, "y": 0.05, "z": 0}, "wrap": false}"#,
        r#", "ParticleMotion": {"drag": 2.0, "noise": 0.3, "noise_frequency": 1.0, "gravity_along_emitter": false}"#,
        r#", "ParticleSizeRange": {"min": 0.2, "max": 2.0}"#,
        r#", "ParticleCurves": {"colors": [{"at": 0.0, "color": {"r": 1, "g": 0, "b": 0, "a": 1}}, {"at": 1.0, "color": {"r": 0, "g": 0, "b": 1, "a": 1}}], "sizes": [{"at": 0.0, "size": 0.05}, {"at": 1.0, "size": 0.3}]}"#,
        r#", "ParticleStretch": {"seconds": 0.2}"#,
        r#", "ParticleTrail": {"seconds": 0.3, "segments": 6, "end_width": 0.3}"#,
        r#", "ParticleFrames": {"columns": 2, "rows": 2, "fps": 3.0, "random_start": true}"#,
        r#", "ParticleLit": {"amount": 1.0}"#,
    ];
    // A round image, so a frame of the sheet differs from the whole image.
    let emitter = r#"{"image": "builtin:circle"}"#;
    let (plain, _) = render(&gpu, &custom(emitter, "", (0.0, -1.0), NO_TURN, 0.0, 90));
    for extra in parts {
        let (a, _) = render(&gpu, &custom(emitter, extra, (0.0, -1.0), NO_TURN, 0.0, 90));
        let (b, _) = render(&gpu, &custom(emitter, extra, (0.0, -1.0), NO_TURN, 0.0, 90));
        assert!(a == b, "same tick, different picture: {extra}");
        assert!(a != plain, "the part changed nothing: {extra}");
    }
}

/// A camera at (0, 0, 4) facing -Z and one large white particle cloud at (0, 0, 0.1), drawn
/// with `samples`; `wall` puts a black wall whose face is at z = 0 just behind it, `soft`
/// adds `ParticleSoft` with that distance; `resources` is the scene's resources object.
fn soft_scene(gpu: &Gpu, (wall, soft): (bool, Option<f32>), samples: u32, resources: &str) -> Vec<u8> {
    soft_scene_in(gpu, (wall, soft), samples, resources, None).0
}

/// [`soft_scene`], drawn for both eyes of a headset when `stereo` says whether in one pass;
/// also the views the frame drew.
fn soft_scene_in(
    gpu: &Gpu,
    (wall, soft): (bool, Option<f32>),
    samples: u32,
    resources: &str,
    stereo: Option<bool>,
) -> (Vec<u8>, u32) {
    let wall = if wall {
        r#", {"id": 3, "name": "wall", "components": {
            "Material": {"base_color": {"r": 0, "g": 0, "b": 0, "a": 1}, "metallic": 0.0, "roughness": 1.0},
            "Model": {"asset": "primitive:cube"},
            "Transform": {"translation": {"x": 0, "y": 0, "z": -0.5}, "rotation": {"x": 0, "y": 0, "z": 0, "w": 1}, "scale": {"x": 6, "y": 6, "z": 1}}}}"#
    } else {
        ""
    };
    let soft = soft.map_or(String::new(), |d| {
        format!(r#", "ParticleSoft": {{"distance": {d}}}"#)
    });
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1, "resources": {resources},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 60.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 4}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "cloud", "components": {{
            "ParticleEmitter": {{"rate": 4.0, "lifetime": 1.0, "speed": 0.0, "spread_degrees": 0.0,
              "radius": 0.0, "gravity": 0.0, "start_size": 1.5, "end_size": 1.5,
              "start_color": {{"r": 1, "g": 1, "b": 1, "a": 0.5}}, "end_color": {{"r": 1, "g": 1, "b": 1, "a": 0.5}},
              "image": "builtin:white", "blend": "Alpha", "seed": 7}}{soft},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0.1}}, "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}}{wall}
        ]}}"#
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    sim.run(60);
    let mut off = Offscreen::new(gpu, W, H, samples, repo().join("examples"));
    if let Some(single) = stereo {
        off.set_single_pass_stereo(gpu, single);
        let frame = extract(&sim.world);
        off.render_eyes(gpu, &frame, None, 2, 0.064).unwrap();
        let stats = off.render_eyes(gpu, &frame, None, 2, 0.064).unwrap();
        return (off.read_pixels(gpu).unwrap(), stats.views);
    }
    off.render(gpu, &extract(&sim.world), None).unwrap();
    (off.read_pixels(gpu).unwrap(), 1)
}

/// Soft particles (REN-13): a cloud 0.1 m in front of a wall fades more the longer its soft
/// distance, multisampled or not, and is whole when the wall is beyond that distance; with
/// nothing behind it (sky) a soft cloud draws exactly as a hard one; the same frame draws the
/// same picture. (The picture is display-encoded, so brightness is not linear in the fade.)
#[test]
fn soft_particles_fade_before_surfaces() {
    let Some(gpu) = gpu() else { return };
    let mid = |p: &[u8]| band(p, W / 3, 2 * W / 3);
    for samples in [4, 1] {
        let hard = mid(&soft_scene(&gpu, (true, None), samples, "{}"));
        assert!(
            hard > 100_000,
            "{samples}x: the hard cloud shows over the wall ({hard})"
        );
        // 0.1 m in front of a 0.05 m fade: whole.
        let short = mid(&soft_scene(&gpu, (true, Some(0.05)), samples, "{}"));
        assert_eq!(short, hard, "{samples}x: beyond its distance a particle is whole");
        let mut last = hard;
        for d in [0.2, 1.0, 10.0] {
            let soft = soft_scene(&gpu, (true, Some(d)), samples, "{}");
            let s = mid(&soft);
            assert!(
                s < last && s > 0,
                "{samples}x, {d} m: fades more ({s} after {last})"
            );
            assert!(
                soft == soft_scene(&gpu, (true, Some(d)), samples, "{}"),
                "{samples}x: same picture"
            );
            last = s;
        }
        let open_hard = soft_scene(&gpu, (false, None), samples, "{}");
        let open_soft = soft_scene(&gpu, (false, Some(1.0)), samples, "{}");
        assert!(
            open_hard == open_soft,
            "{samples}x: nothing behind, nothing changes"
        );
    }
    // Into the floating-point target of bloom, and at a scaled-down world image.
    for resources in [
        r#"{"Bloom": {"threshold": 1.0, "intensity": 0.1}}"#,
        r#"{"RenderScale": {"scale": 0.5, "sharpness": 0.0}}"#,
    ] {
        let hard = mid(&soft_scene(&gpu, (true, None), 4, resources));
        let soft = mid(&soft_scene(&gpu, (true, Some(1.0)), 4, resources));
        assert!(
            soft * 10 < hard * 8 && soft > 0,
            "{resources}: fades ({soft} vs {hard})"
        );
    }
}

/// Decision 0872: in a headset that draws both eyes in one pass, soft particles keep the one
/// pass and read their eye's layer of both eyes' depth copy: the same eye as a pass per eye,
/// faded.
#[test]
fn soft_particles_keep_one_pass_for_both_eyes() {
    let Some(gpu) = gpu() else { return };
    let mid = |p: &[u8]| band(p, W / 3, 2 * W / 3);
    for samples in [4, 1] {
        let (two, views) = soft_scene_in(&gpu, (true, Some(1.0)), samples, "{}", Some(false));
        assert_eq!(views, 2);
        let (one, views) = soft_scene_in(&gpu, (true, Some(1.0)), samples, "{}", Some(true));
        if views == 1 {
            let most = one
                .iter()
                .zip(&two)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap_or(0);
            assert!(most <= 2, "{samples}x: the same eye either way (off by {most})");
        } else {
            eprintln!("no one-pass stereo on {}", gpu.describe());
        }
        let (hard, _) = soft_scene_in(&gpu, (true, None), samples, "{}", Some(true));
        assert!(mid(&one) * 10 < mid(&hard) * 8, "{samples}x: fades");
    }
}

/// Decision 0357: while the game is paused an emitter stands at the end of the last tick that
/// ran, and one on a `WhilePaused` entity goes on with the tick counter. Extraction only.
#[test]
fn a_paused_game_freezes_its_emitters_but_not_live_ones() {
    let text = std::fs::read_to_string(repo().join("examples/particles.scene.json")).unwrap();
    let mut scene: serde_json::Value = serde_json::from_str(&text).unwrap();
    scene["resources"]["TimeControl"] =
        serde_json::json!({ "paused": false, "scale": 1.0, "paused_ticks": 0 });
    let emitters: Vec<u64> = scene["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["components"].get("ParticleEmitter").is_some())
        .map(|e| e["id"].as_u64().unwrap())
        .collect();
    assert!(emitters.len() >= 2, "the example has several emitters");
    let live = emitters[0];
    for e in scene["entities"].as_array_mut().unwrap() {
        if e["id"].as_u64() == Some(live) {
            e["components"]["WhilePaused"] = serde_json::json!({});
        }
    }
    let mut sim = Sim::from_text(&scene.to_string(), None, default_registry(), 1).unwrap();
    sim.run(30);
    let frame = extract(&sim.world);
    assert!(frame.particles.iter().all(|p| p.frozen_at.is_none()));
    sim.world.resource_mut::<engine_core::time::TimeControl>().paused = true;
    sim.run(45);
    let frame = extract(&sim.world);
    let dt = f64::from(engine_core::builtin::DEFAULT_DT);
    for p in &frame.particles {
        if p.entity == live {
            assert_eq!(p.frozen_at, None);
        } else {
            // Ticks 0 to 29 ran; the pause holds from tick 30, so game time stands at 30 dt.
            let at = p.frozen_at.expect("a paused emitter is frozen");
            assert!((at - 30.0 * dt).abs() < 1e-9, "{at}");
        }
    }
}
