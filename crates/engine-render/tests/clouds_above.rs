//! The cloud layer seen from inside and above (REN-16, decision 0598). GPU tests skip without
//! a GPU unless SPROUTYARD_REQUIRE_GPU=1. Set SPROUTYARD_UPDATE_REFERENCES=1 to rewrite the
//! reference images (`examples/reference/clouds-above-*.png`).
//!
//! `examples/clouds-above.scene.json` (built by `examples/clouds-above.ops.json`) is a coast
//! under a weather field: a cloud front with rain in its core crosses land and sea, seen from
//! 50 km up. Each test moves the camera or changes resources in code.
//! `examples/clouds-above-round.scene.json` (built by `examples/clouds-above-round.ops.json`)
//! is a round world of 100 km radius with fronts and showers on its faces, seen whole.

use engine_core::Sim;
use engine_core::clouds::{CloudQuality, Clouds};
use engine_core::spatial::Transform;
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use std::path::{Path, PathBuf};

const REF_SIZE: (u32, u32) = (320, 180);

/// Half resolution is compared at a size where its half image still holds the layer's detail.
const BIG: (u32, u32) = (960, 540);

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

fn modules() -> engine_core::Modules {
    std::sync::Arc::new(vec![
        Box::new(engine_weather::WeatherModule) as Box<dyn engine_core::Module>
    ])
}

/// A scene from its text with the weather module, after one tick.
fn sim(text: &str) -> Sim {
    let mut s = Sim::with_modules(text, None, 1, modules(), repo()).unwrap();
    s.run(1);
    s
}

/// The example, with `edit` applied to its JSON, after one tick.
fn scene_with(edit: impl Fn(&mut serde_json::Value)) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/clouds-above.scene.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    edit(&mut json);
    sim(&json.to_string())
}

fn scene() -> Sim {
    scene_with(|_| {})
}

/// The camera (scene id 1) moved to `at`, looking at `target`.
fn place_camera(s: &mut Sim, at: [f32; 3], target: [f32; 3]) {
    let mut q = s.world.query::<(
        &engine_core::scene::SceneId,
        &mut Transform,
        &mut engine_core::spatial::LookAt,
    )>();
    for (id, mut t, mut look) in q.iter_mut(&mut s.world) {
        if id.0 == 1 {
            t.translation = engine_core::spatial::Vec3::new(at[0], at[1], at[2]);
            look.target = engine_core::spatial::Vec3::new(target[0], target[1], target[2]);
        }
    }
    s.run(1);
}

fn render(gpu: &Gpu, s: &Sim) -> Vec<u8> {
    render_sized(gpu, s, REF_SIZE)
}

fn render_sized(gpu: &Gpu, s: &Sim, size: (u32, u32)) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, size.0, size.1, 4, repo().join("examples"));
    off.render(gpu, &extract(&s.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

fn check_reference(name: &str, pixels: &[u8], gpu: &Gpu) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(REF_SIZE.0, REF_SIZE.1, pixels)).unwrap();
        return;
    }
    let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), REF_SIZE);
    let d = diff(pixels, &reference.rgba, REFERENCE_THRESHOLD);
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

/// Pixels that differ between two images.
fn changed(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x != y)
        .count()
}

fn round() -> Sim {
    sim(&std::fs::read_to_string(repo().join("examples/clouds-above-round.scene.json")).unwrap())
}

/// The camera on the coast, under the front's rain core, looking along it.
const GROUND: ([f32; 3], [f32; 3]) = ([-28000.0, 30.0, -4000.0], [0.0, 800.0, 4000.0]);

/// The climb: below the base, inside the layer and over its top (base 2000 m, top 3200 m).
const CLIMB: [(&str, f32); 3] = [("below", 1900.0), ("inside", 2600.0), ("above", 3400.0)];

/// Makes one of the scenes to compare.
type Make = fn() -> Sim;

fn climb_inside() -> Sim {
    climb_at(2600.0)
}

fn climb_at(h: f32) -> Sim {
    let mut s = scene();
    place_camera(&mut s, [-30000.0, h, -6000.0], [-25000.0, h - 1500.0, 0.0]);
    s
}

#[test]
fn a_front_over_a_coast_from_50_km_up() {
    let Some(gpu) = gpu() else { return };
    let s = scene();
    let frame = extract(&s.world);
    let far = frame
        .cloud_far
        .as_ref()
        .expect("the weather field gives a far grid");
    assert!(far.any_rain(), "the front's core rains");
    // From 50 km up the grid's cells grow until it reaches past the horizon haze.
    assert!(far.cell_m * far.cols as f32 >= 12.0 * (50000.0 - 3200.0));
    let px = render(&gpu, &s);
    let mut bare = scene();
    bare.world.remove_resource::<Clouds>();
    assert!(
        changed(&px, &render(&gpu, &bare)) > 20000,
        "the layer shows from above"
    );
    check_reference("clouds-above-front", &px, &gpu);
}

#[test]
fn the_same_front_from_the_ground() {
    let Some(gpu) = gpu() else { return };
    let mut s = scene();
    place_camera(&mut s, GROUND.0, GROUND.1);
    check_reference("clouds-above-ground", &render(&gpu, &s), &gpu);
}

#[test]
fn a_climb_through_the_layer_at_three_heights() {
    let Some(gpu) = gpu() else { return };
    let mut shots = Vec::new();
    for (name, h) in CLIMB {
        let px = render(&gpu, &climb_at(h));
        check_reference(&format!("clouds-above-climb-{name}"), &px, &gpu);
        shots.push(px);
    }
    assert!(changed(&shots[0], &shots[1]) > 10000);
    assert!(changed(&shots[1], &shots[2]) > 10000);
}

/// Crossing the base or the top by a metre changes the picture by a little, not a jump.
#[test]
fn crossing_the_base_or_top_does_not_jump() {
    let Some(gpu) = gpu() else { return };
    for edge in [2000.0, 3200.0] {
        let under = render(&gpu, &climb_at(edge - 0.5));
        let over = render(&gpu, &climb_at(edge + 0.5));
        let d = diff(&under, &over, REFERENCE_THRESHOLD);
        eprintln!("crossing {edge} m: {d:?}");
        assert!(d.mean < 3.0, "crossing {edge} m jumps: {d:?}");
    }
}

#[test]
fn a_round_world_with_weather_seen_whole() {
    let Some(gpu) = gpu() else { return };
    let s = round();
    let frame = extract(&s.world);
    let c = frame.clouds.as_ref().expect("clouds");
    let planet = c.planet().expect("the layer is a shell round the world");
    assert_eq!(planet.radius, 100000.0);
    let far = frame.cloud_far.as_ref().expect("the faces' cells");
    // Each face carries a ring of the cells across its edges (REN-20).
    assert_eq!((far.cols, far.rows), (6 * 21, 21));
    let px = render(&gpu, &s);
    let mut bare = round();
    bare.world.remove_resource::<Clouds>();
    assert!(changed(&px, &render(&gpu, &bare)) > 10000, "the shell shows");
    check_reference("clouds-above-round", &px, &gpu);
}

/// Without `Clouds` nothing of this package runs: the far grid is not made, and the quality
/// setting alone changes no pixel.
#[test]
fn without_clouds_nothing_changes() {
    let Some(gpu) = gpu() else { return };
    let mut plain = scene();
    plain.world.remove_resource::<Clouds>();
    let mut quality = scene();
    quality.world.remove_resource::<Clouds>();
    quality.world.insert_resource(CloudQuality {
        half_resolution: true,
    });
    for s in [&plain, &quality] {
        let frame = extract(&s.world);
        assert!(frame.clouds.is_none() && frame.cloud_far.is_none());
    }
    assert_eq!(changed(&render(&gpu, &plain), &render(&gpu, &quality)), 0);
}

/// Half resolution draws nearly the full picture, in stereo eye by eye (one-pass stereo steps
/// aside, and agrees with drawing each eye on its own), and at a scaled-down world image.
#[test]
fn half_resolution_stereo_and_render_scale() {
    let Some(gpu) = gpu() else { return };
    let half = |mut s: Sim| {
        s.world.insert_resource(CloudQuality {
            half_resolution: true,
        });
        s
    };
    // The half image loses the finest detail, so it is held to a fraction of what the layer
    // changes at all.
    let views: [(&str, Make); 3] = [("above", scene), ("climb", climb_inside), ("round", round)];
    for (name, make) in views {
        let a = render_sized(&gpu, &make(), BIG);
        let b = render_sized(&gpu, &half(make()), BIG);
        let mut bare = make();
        bare.world.remove_resource::<Clouds>();
        let none = render_sized(&gpu, &bare, BIG);
        let d = diff(&a, &b, REFERENCE_THRESHOLD);
        let all = diff(&a, &none, REFERENCE_THRESHOLD);
        eprintln!("{name}: half resolution vs full {d:?}; clouds vs none {all:?}");
        assert!(
            d.mean < 0.25 * all.mean,
            "{name}: half resolution {d:?} vs {all:?}"
        );
    }
    for halved in [false, true] {
        let mut s = scene();
        place_camera(&mut s, GROUND.0, GROUND.1);
        let s = if halved { half(s) } else { s };
        let frame = extract(&s.world);
        let mut pictures = Vec::new();
        for single in [false, true] {
            let mut off = Offscreen::new(&gpu, REF_SIZE.0 / 2, REF_SIZE.1, 4, repo().join("examples"));
            if !off.set_single_pass_stereo(&gpu, single) && single {
                eprintln!("skipping the multiview half: none on {}", gpu.describe());
                return;
            }
            off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
            pictures.push(off.read_pixels(&gpu).unwrap());
        }
        let d = diff(&pictures[0], &pictures[1], REFERENCE_THRESHOLD);
        assert!(d.max <= 2, "half {halved}: single-pass stereo differs: {d:?}");
    }
    for halved in [false, true] {
        let with = |clouds: bool| {
            let mut s = scene_with(|j| {
                j["resources"]["RenderScale"] = serde_json::json!({"scale": 0.5, "sharpness": 0.0});
            });
            if halved {
                s = half(s);
            }
            if !clouds {
                s.world.remove_resource::<Clouds>();
            }
            render(&gpu, &s)
        };
        let n = changed(&with(true), &with(false));
        assert!(
            n > 20000,
            "half {halved}: at render scale the layer changed only {n} pixels"
        );
    }
}
