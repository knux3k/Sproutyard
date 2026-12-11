//! See-through surfaces that read the scene (REN-9, decisions 0395 and 0396). GPU tests: they
//! skip without a GPU unless SPROUTYARD_REQUIRE_GPU=1. SPROUTYARD_UPDATE_REFERENCES=1 rewrites
//! the reference images.
//!
//! `examples/see-through.scene.json` is a row of coloured posts behind a clear pane that bends
//! them, a frosted pane, a tinted glass ball and shallow water fading in at a block;
//! `examples/see-through-crossing.scene.json` is two panes crossing in an X. The other tests
//! draw a small stage built here: a camera looking down -z at a striped wall, a pane between.

use engine_core::see_through::SeeThrough;
use engine_core::{Sim, default_registry};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{FrameData, Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const SIZE: (u32, u32) = (480, 270);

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

fn example(name: &str) -> Sim {
    let text = std::fs::read_to_string(repo().join(format!("examples/{name}.scene.json"))).unwrap();
    Sim::from_text(&text, None, default_registry(), 1).unwrap()
}

fn draw_sized(gpu: &Gpu, frame: &FrameData, size: (u32, u32), samples: u32) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, size.0, size.1, samples, repo().join("examples"));
    off.render(gpu, frame, None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn draw(gpu: &Gpu, frame: &FrameData, samples: u32) -> Vec<u8> {
    draw_sized(gpu, frame, SIZE, samples)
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

fn rgb(pixels: &[u8], (x, y): (u32, u32)) -> [u8; 3] {
    let i = ((y * SIZE.0 + x) * 4) as usize;
    [pixels[i], pixels[i + 1], pixels[i + 2]]
}

/// Pixels of a rectangle that differ by more than 8 levels in some channel.
fn changed(a: &[u8], b: &[u8], (x0, y0, x1, y1): (u32, u32, u32, u32)) -> usize {
    let mut n = 0;
    for y in y0..y1 {
        for x in x0..x1 {
            let (p, q) = (rgb(a, (x, y)), rgb(b, (x, y)));
            n += usize::from((0..3).any(|c| p[c].abs_diff(q[c]) > 8));
        }
    }
    n
}

/// Every entity's `SeeThrough` replaced by `f(old)` (`None` removes it).
fn with_see_through(mut sim: Sim, f: impl Fn(SeeThrough) -> Option<SeeThrough>) -> Sim {
    let mut q = sim.world.query::<(bevy_ecs::entity::Entity, &SeeThrough)>();
    let found: Vec<_> = q.iter(&sim.world).map(|(e, s)| (e, *s)).collect();
    for (e, s) in found {
        match f(s) {
            Some(new) => {
                sim.world.entity_mut(e).insert(new);
            }
            None => {
                sim.world.entity_mut(e).remove::<SeeThrough>();
            }
        }
    }
    sim
}

/// The stage: camera at the origin looking down -z at a wall of vertical stripes 6 m out,
/// a pane 2 m out filling the middle of the view, with `pane` as its `SeeThrough`
/// (none when `None`) and `resources` (comma separated).
fn stage(pane: Option<SeeThrough>, resources: &[&str]) -> Sim {
    let mut stripes = String::new();
    for k in 0..12 {
        let x = -3.3 + 0.6 * k as f32;
        let c = if k % 2 == 0 {
            "1, \"g\": 0.1, \"b\": 0.1"
        } else {
            "0.1, \"g\": 0.2, \"b\": 1"
        };
        stripes.push_str(&format!(
            r#", {{"id": {id}, "name": "stripe", "components": {{
                "Model": {{"asset": "primitive:cube"}},
                "Material": {{"base_color": {{"r": {c}, "a": 1}}, "metallic": 0, "roughness": 1}},
                "Transform": {{"translation": {{"x": {x}, "y": 0, "z": -6}},
                  "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 0.6, "y": 6, "z": 0.2}}}}}}}}"#,
            id = 10 + k,
        ));
    }
    let text = format!(
        r#"{{"format": "marionette.scene", "version": 1,
        "resources": {{ "AmbientLight": {{"color": {{"r": 1, "g": 1, "b": 1, "a": 1}}, "intensity": 1}}
            {more} }},
        "entities": [
          {{"id": 1, "name": "camera", "components": {{
            "Camera": {{"clear_color": {{"r": 0, "g": 0, "b": 0, "a": 1}},
              "projection": {{"Perspective": {{"far": 100.0, "fov_y_degrees": 40.0, "near": 0.1}}}}}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": 0}},
              "rotation": {{"x": 0, "y": 0, "z": 0, "w": 1}}, "scale": {{"x": 1, "y": 1, "z": 1}}}}}}}},
          {{"id": 2, "name": "pane", "components": {{
            "Model": {{"asset": "primitive:cube"}},
            "Material": {{"base_color": {{"r": 1, "g": 1, "b": 1, "a": 0.3}}, "metallic": 0, "roughness": 0.5}},
            "Transform": {{"translation": {{"x": 0, "y": 0, "z": -2}},
              "rotation": {{"x": 0, "y": 0.2588, "z": 0, "w": 0.9659}}, "scale": {{"x": 1.2, "y": 1.2, "z": 0.1}}}}}}}}
          {stripes}
        ]}}"#,
        more = resources.iter().map(|r| format!(", {r}")).collect::<String>(),
    );
    let mut sim = Sim::from_text(&text, None, default_registry(), 1).unwrap();
    if let Some(s) = pane {
        let mut q = sim
            .world
            .query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>();
        let e = q
            .iter(&sim.world)
            .find(|(_, id)| id.0 == 2)
            .map(|(e, _)| e)
            .unwrap();
        sim.world.entity_mut(e).insert(s);
    }
    sim
}

/// The pane's middle, where it covers the stripes.
const PANE: (u32, u32, u32, u32) = (200, 100, 280, 170);

#[test]
fn glass_over_a_scene_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let on = draw(&gpu, &extract(&example("see-through").world), 4);
    let off = draw(
        &gpu,
        &extract(&with_see_through(example("see-through"), |_| None).world),
        4,
    );
    let n = changed(&on, &off, (0, 0, SIZE.0, SIZE.1));
    eprintln!("pixels changed by reading the scene: {n}");
    assert!(n > 2000, "the glass looks as plain alpha");
    check_reference(&gpu, "see-through", &on);
}

#[test]
fn crossing_panes_match_their_reference_in_any_order() {
    let Some(gpu) = gpu() else { return };
    let sim = example("see-through-crossing");
    let on = draw(&gpu, &extract(&sim.world), 4);
    // The same panes listed the other way round: the blend does not depend on order.
    let mut frame = extract(&sim.world);
    frame.meshes.reverse();
    let reversed = draw(&gpu, &frame, 4);
    let d = diff(&on, &reversed, REFERENCE_THRESHOLD);
    eprintln!("reversed order: {d:?}");
    assert!(d.max <= 2, "the crossing blend depends on order: {d:?}");
    check_reference(&gpu, "see-through-crossing", &on);
}

/// A `SeeThrough` that bends, blurs, tints and fades nothing draws as plain alpha does, at 1x
/// and 4x, with fog and into the bloom target: the copies hold the scene as the target did,
/// and nothing is fogged twice.
#[test]
fn neutral_settings_draw_as_plain_alpha() {
    let Some(gpu) = gpu() else { return };
    let fog = r#""Fog": {"color": {"r": 0.6, "g": 0.6, "b": 0.6, "a": 1}, "density": 0.15}"#;
    let bloom = r#""Bloom": {"threshold": 1.0, "intensity": 0.0}"#;
    for resources in [vec![], vec![fog], vec![fog, bloom]] {
        for samples in [1, 4] {
            let plain = draw(&gpu, &extract(&stage(None, &resources).world), samples);
            let neutral = draw(
                &gpu,
                &extract(&stage(Some(SeeThrough::default()), &resources).world),
                samples,
            );
            let d = diff(&plain, &neutral, REFERENCE_THRESHOLD);
            eprintln!("{samples}x {resources:?}: {d:?}");
            // At 1x the same pixels. At 4x the pane's edge pixels differ a little: plain alpha
            // blends each sample over its own, the copy holds their mean.
            let same = if samples == 1 {
                d.max <= 3
            } else {
                d.over_threshold == 0.0 && d.mean < 0.1
            };
            assert!(same, "{samples}x {resources:?}: {d:?}");
        }
    }
}

#[test]
fn refraction_blur_and_tint_change_what_is_behind() {
    let Some(gpu) = gpu() else { return };
    let base = SeeThrough::default();
    let plain = draw(&gpu, &extract(&stage(Some(base), &[]).world), 4);
    if let Ok(dir) = std::env::var("SEE_THROUGH_DUMP") {
        std::fs::write(format!("{dir}/stage.png"), encode_png(SIZE.0, SIZE.1, &plain)).unwrap();
    }
    let bent = draw(
        &gpu,
        &extract(
            &stage(
                Some(SeeThrough {
                    refraction: 1.5,
                    thickness: 1.0,
                    ..base
                }),
                &[],
            )
            .world,
        ),
        4,
    );
    let n = changed(&plain, &bent, PANE);
    assert!(n > 1000, "refraction moved only {n} pixels");
    let frosted = draw(
        &gpu,
        &extract(&stage(Some(SeeThrough { blur: 1.0, ..base }), &[]).world),
        4,
    );
    // Blur softens the stripes' edges behind the pane: less difference between neighbours.
    let detail = |p: &[u8]| -> u64 {
        let mut sum = 0u64;
        for y in PANE.1..PANE.3 {
            for x in PANE.0..PANE.2 - 1 {
                let (a, b) = (rgb(p, (x, y)), rgb(p, (x + 1, y)));
                sum += (0..3).map(|c| u64::from(a[c].abs_diff(b[c])).pow(2)).sum::<u64>();
            }
        }
        sum
    };
    let (sharp, soft) = (detail(&plain), detail(&frosted));
    assert!(soft * 2 < sharp, "blur: detail {sharp} -> {soft}");
    let green = SeeThrough {
        tint: engine_core::spatial::Color {
            r: 0.0,
            g: 1.0,
            b: 0.0,
            a: 1.0,
        },
        ..base
    };
    let tinted = draw(&gpu, &extract(&stage(Some(green), &[]).world), 4);
    let (a, b) = (rgb(&plain, (240, 135)), rgb(&tinted, (240, 135)));
    assert!(b[0] < a[0] && b[2] < a[2], "tint: {a:?} -> {b:?}");
}

/// With `fade` longer than the gap to the wall the pane all but vanishes where it stands in
/// front of it; without, it shows.
#[test]
fn fade_hides_the_surface_near_geometry() {
    let Some(gpu) = gpu() else { return };
    let none = draw(&gpu, &extract(&stage(None, &[]).world), 4);
    let empty = {
        let mut sim = stage(None, &[]);
        let mut q = sim
            .world
            .query::<(bevy_ecs::entity::Entity, &engine_core::scene::SceneId)>();
        let e = q
            .iter(&sim.world)
            .find(|(_, id)| id.0 == 2)
            .map(|(e, _)| e)
            .unwrap();
        sim.world.despawn(e);
        draw(&gpu, &extract(&sim.world), 4)
    };
    let faded = draw(
        &gpu,
        &extract(
            &stage(
                Some(SeeThrough {
                    fade: 100.0,
                    ..Default::default()
                }),
                &[],
            )
            .world,
        ),
        4,
    );
    let shown = changed(&none, &empty, PANE);
    let left = changed(&faded, &empty, PANE);
    eprintln!("pane shows in {shown} pixels plain, {left} faded");
    assert!(shown > 4000 && left * 20 < shown, "faded: {left}, plain: {shown}");
}

/// Two eyes (each its own pass while the scene is read), render scale, bloom and a post
/// shader all draw the glass.
#[test]
fn works_in_stereo_with_render_scale_and_bloom() {
    let Some(gpu) = gpu() else { return };
    let frame = extract(&example("see-through").world);
    let plain = extract(&with_see_through(example("see-through"), |_| None).world);
    for samples in [1, 4] {
        let one = draw(&gpu, &frame, samples);
        let mut off = Offscreen::new(&gpu, SIZE.0, SIZE.1, samples, repo().join("examples"));
        off.set_single_pass_stereo(&gpu, true);
        let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        assert_eq!(stats.views, 2, "{samples}x: each eye in its own pass");
        let eye = off.read_pixels(&gpu).unwrap();
        off.render_eyes(&gpu, &plain, None, 2, 0.064).unwrap();
        let eye_plain = off.read_pixels(&gpu).unwrap();
        assert!(
            changed(&eye, &eye_plain, (0, 0, SIZE.0, SIZE.1)) > 1000,
            "{samples}x: the eye's glass is plain"
        );

        let mut scaled = frame.clone();
        scaled.scale = Some(engine_render::scale::ScaleSettings {
            scale: 0.75,
            sharpness: 0.0,
            foveation: 0.0,
        });
        let small = draw(&gpu, &scaled, samples);
        let d = diff(&small, &one, REFERENCE_THRESHOLD);
        eprintln!("{samples}x render scale 0.75 vs native: {d:?}");
        assert!(d.mean < 12.0, "{samples}x: {d:?}");

        let mut glowing = example("see-through");
        glowing.world.insert_resource(engine_core::spatial::Bloom {
            threshold: 10.0,
            intensity: 0.0,
        });
        let bloom = draw(&gpu, &extract(&glowing.world), samples);
        let d = diff(&bloom, &one, REFERENCE_THRESHOLD);
        eprintln!("{samples}x bloom target vs final: {d:?}");
        assert!(d.mean < 3.0, "{samples}x: {d:?}");
    }
}
