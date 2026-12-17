//! Clouds from each round world's own weather (REN-20, decision 0654). GPU tests skip without a
//! GPU unless SPROUTYARD_REQUIRE_GPU=1. Set SPROUTYARD_UPDATE_REFERENCES=1 to rewrite the
//! reference images (`examples/reference/world-clouds-*.png`).
//!
//! `examples/world-clouds.scene.json` (built by `examples/world-clouds.ops.json`) is a planet
//! of 100 km radius and a moon of 25 km, each with its own `WorldWeather` (recipes
//! `world-clouds.weather.json` and `world-clouds-moon.weather.json`), seen from orbit (camera,
//! scene id 3) and from the planet's ground (scene id 7) after 160 ticks: a front over the
//! planet's top face reaching over its edges, and broken cloud all over the moon.

use engine_core::Sim;
use engine_core::clouds::Clouds;
use engine_core::round::Sphere;
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, soften, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, extract};
use engine_weather::globe::{Globes, sample_face};
use std::path::{Path, PathBuf};

const REF_SIZE: (u32, u32) = (320, 180);
const TICKS: u64 = 160;
const PLANET: u64 = 1;
const MOON: u64 = 5;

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

/// The example after [`TICKS`] ticks, with `edit` applied to its JSON first.
fn scene_with(edit: impl Fn(&mut serde_json::Value)) -> Sim {
    let text = std::fs::read_to_string(repo().join("examples/world-clouds.scene.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&text).unwrap();
    edit(&mut json);
    let modules: engine_core::Modules = std::sync::Arc::new(vec![
        Box::new(engine_weather::WeatherModule) as Box<dyn engine_core::Module>
    ]);
    let mut s = Sim::with_modules(&json.to_string(), None, 1, modules, repo().join("examples")).unwrap();
    s.run(TICKS);
    s
}

fn scene() -> Sim {
    scene_with(|_| {})
}

/// Removes the entities with these scene ids.
fn without(ids: &'static [u64]) -> impl Fn(&mut serde_json::Value) {
    move |json| {
        let list = json["entities"].as_array_mut().unwrap();
        list.retain(|e| !ids.contains(&e["id"].as_u64().unwrap()));
    }
}

fn render(gpu: &Gpu, s: &Sim) -> Vec<u8> {
    let mut off = Offscreen::new(gpu, REF_SIZE.0, REF_SIZE.1, 4, repo().join("examples"));
    off.render(gpu, &extract(&s.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

/// `soft`: compare after the 3 by 3 blur (decision 0764), for a view whose differences between
/// GPUs are single pixels on hard cloud edges.
fn check_reference(name: &str, pixels: &[u8], gpu: &Gpu, soft: bool) {
    let path = repo().join(format!("examples/reference/{name}.png"));
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        std::fs::write(&path, encode_png(REF_SIZE.0, REF_SIZE.1, pixels)).unwrap();
        return;
    }
    let reference = decode_png(&std::fs::read(&path).expect("reference image exists")).unwrap();
    assert_eq!((reference.width, reference.height), REF_SIZE);
    let d = if soft {
        diff(
            &soften(pixels, REF_SIZE.0),
            &soften(&reference.rgba, REF_SIZE.0),
            REFERENCE_THRESHOLD,
        )
    } else {
        diff(pixels, &reference.rgba, REFERENCE_THRESHOLD)
    };
    eprintln!("{name} on {}: {d:?}", gpu.describe());
    assert!(
        within_reference_tolerance(&d),
        "{name}: {d:?} on {}",
        gpu.describe()
    );
}

fn changed(a: &[u8], b: &[u8]) -> usize {
    a.as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .filter(|(x, y)| x != y)
        .count()
}

/// Cover as the far grid holds it (16 bits) from a weather sample's thousandths.
fn cover(cloud: i32) -> f32 {
    (cloud as f32 / 1000.0).clamp(0.0, 1.0)
}

/// Every world's far cells are its own weather as `weather_read` reads it (`sample_face`, by
/// metres on the weather's own sphere), inside each face and in the ring round it: a ring
/// cell is the cell one far cell past the edge, carried onto the face it lies on.
#[test]
fn each_world_draws_its_own_weather_with_rings_across_edges() {
    let s = scene();
    let frame = extract(&s.world);
    let c = frame.clouds.as_ref().expect("clouds");
    assert!(
        c.worlds.iter().all(Option::is_some),
        "planet and moon both under the layer"
    );
    let far = frame.cloud_far.as_ref().expect("the worlds' cells");
    // Each world at its own weather's cells a face: the planet's 32, the moon's 8.
    assert_eq!((far.worlds, far.rows, far.cols, far.rows2), (2, 34, 6 * 34, 10));
    assert_eq!(far.cells.len(), 6 * 34 * 34 + 6 * 10 * 10);
    let globes = s.world.resource::<Globes>();
    let unit = Sphere::new(1.0, 1.0);
    let mut clouded = [0usize; 2];
    for (k, (id, n, start)) in [(PLANET, 32usize, 0usize), (MOON, 8, 6 * 34 * 34)]
        .into_iter()
        .enumerate()
    {
        let rows = n + 2;
        let side = globes.list[&id].sphere.side;
        for j in 0..rows {
            for i in 0..6 * rows {
                let (f, a) = (i / rows, i % rows);
                let (u, v) = ((a as f64 - 0.5) / n as f64, (j as f64 - 0.5) / n as f64);
                let (f, u, v) = if (0.0..=1.0).contains(&u) && (0.0..=1.0).contains(&v) {
                    (f, u, v)
                } else {
                    let (g, u2, v2) = unit.locate(unit.dir_at(f, u, v));
                    // A ring cell lies on another face (or past a corner on a third).
                    assert!(g != f, "ring cell ({f}, {a}, {j}) stays on its face");
                    (g, u2, v2)
                };
                // A fraction of exactly 1 is the far edge's last cell.
                let inside = |x: f64| (x * side).min(side * (1.0 - 1e-12));
                let w = sample_face(&s.world, Some(id), f, inside(u), inside(v)).expect("inside the face");
                let got = far.cells[start + j * 6 * rows + i];
                assert!(
                    (got[0] - cover(w.cloud)).abs() < 1e-6,
                    "world {id} cell ({i}, {j})"
                );
                clouded[k] += usize::from(got[0] > 0.5);
            }
        }
    }
    assert!(
        clouded[0] > 100 && clouded[1] > 10,
        "both worlds have cloud: {clouded:?}"
    );
}

/// Each face's ring matches the border cells of the face across the edge, so the shader's
/// blend over an edge reads the same four cells from both sides: no seam.
#[test]
fn a_front_over_a_face_edge_has_no_seam() {
    let s = scene();
    let frame = extract(&s.world);
    let far = frame.cloud_far.as_ref().unwrap();
    let rows = far.rows as usize;
    let n = rows - 2;
    let at = |f: usize, a: usize, b: usize| far.cells[b * 6 * rows + f * rows + a][0];
    // Face 2 (+Y, s along +X, t along +Z) meets face 0 (+X, s along +Z, t along +Y) at its
    // s = 1 edge: face 2's cell (n, b) sits against face 0's cell (b, n) (t = 1 edge).
    let mut cloudy_edge = 0;
    for b in 1..=n {
        assert_eq!(at(2, n + 1, b), at(0, b, n), "ring of face 2 at row {b}");
        assert_eq!(at(0, b, n + 1), at(2, n, b), "ring of face 0 at column {b}");
    }
    // The front over face 2 reaches over its edges: its ring has cloud.
    for b in 1..=n {
        for (x, y) in [(0, b), (n + 1, b), (b, 0), (b, n + 1)] {
            cloudy_edge += usize::from(at(2, x, y) > 0.5);
        }
    }
    assert!(cloudy_edge > 0, "the front reaches an edge");
}

#[test]
fn both_worlds_from_orbit() {
    let Some(gpu) = gpu() else { return };
    let s = scene();
    let px = render(&gpu, &s);
    let mut bare = scene();
    bare.world.remove_resource::<Clouds>();
    assert!(changed(&px, &render(&gpu, &bare)) > 5000, "the layer shows");
    // Without the moon's world the moon's cloud is gone: it drew its own.
    let one = render(&gpu, &scene_with(without(&[MOON])));
    assert!(changed(&px, &one) > 2000, "the moon's layer shows");
    check_reference("world-clouds-orbit", &px, &gpu, false);
}

#[test]
fn the_planet_from_its_ground() {
    let Some(gpu) = gpu() else { return };
    // The orbit camera removed: the ground camera is the scene's first.
    let s = scene_with(without(&[3]));
    check_reference("world-clouds-ground", &render(&gpu, &s), &gpu, true);
}

/// What the layer costs a frame on the CPU (the far grid's reads) round two worlds against the
/// flat front of REN-16 (`clouds-above`): `ROUND_CLOUDS_ONLY=round|flat` runs one side, for
/// callgrind.
#[test]
#[ignore]
fn extract_cost() {
    let only = std::env::var("ROUND_CLOUDS_ONLY").unwrap_or_default();
    let time = |s: &Sim| {
        let t = std::time::Instant::now();
        for _ in 0..100 {
            std::hint::black_box(extract(&s.world));
        }
        t.elapsed() / 100
    };
    if only != "flat" {
        eprintln!("round {:?}/frame", time(&scene()));
    }
    if only != "round" {
        let text = std::fs::read_to_string(repo().join("examples/clouds-above.scene.json")).unwrap();
        let modules: engine_core::Modules = std::sync::Arc::new(vec![
            Box::new(engine_weather::WeatherModule) as Box<dyn engine_core::Module>,
        ]);
        let mut flat = Sim::with_modules(&text, None, 1, modules, repo()).unwrap();
        flat.run(1);
        eprintln!("flat {:?}/frame", time(&flat));
    }
}
