//! Decals (REN-7, decisions 0391 and 0392). GPU tests: they skip without a GPU unless
//! SPROUTYARD_REQUIRE_GPU=1. SPROUTYARD_UPDATE_REFERENCES=1 rewrites the reference images.
//!
//! `examples/decals.scene.json` is a wall and a floor with bullet holes (bent normals),
//! scorch, paint, road arrows and a blob shadow; one crate and the ball refuse decals. The
//! 200-decal wall is built here on that scene.

use engine_core::{Sim, default_registry};
use engine_render::assets::{decode_png, encode_png};
use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
use engine_render::{Gpu, Offscreen, RenderStats, extract};
use serde_json::{Value, json};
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

fn example() -> Value {
    let text = std::fs::read_to_string(repo().join("examples/decals.scene.json")).unwrap();
    serde_json::from_str(&text).unwrap()
}

fn sim(json: &Value) -> Sim {
    Sim::from_text(&json.to_string(), None, default_registry(), 1).unwrap()
}

fn render(gpu: &Gpu, json: &Value, (w, h): (u32, u32)) -> (Vec<u8>, RenderStats) {
    let s = sim(json);
    let mut off = Offscreen::new(gpu, w, h, 4, repo().join("examples"));
    let stats = off.render(gpu, &extract(&s.world), None).unwrap();
    (off.read_pixels(gpu).unwrap(), stats)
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

fn entity(id: u64, name: &str, components: Value) -> Value {
    json!({"id": id, "name": name, "components": components})
}

fn transform(t: [f32; 3], q: [f32; 4], s: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": q[0], "y": q[1], "z": q[2], "w": q[3]},
        "scale": {"x": s[0], "y": s[1], "z": s[2]},
    })
}

fn decal(image: &str, size: f32, depth: f32) -> Value {
    json!({"image": image, "size": {"x": size, "y": size}, "depth": depth, "opacity": 1.0,
        "fade_seconds": 0.0, "start_tick": 0})
}

/// The example without its decals, and with `count` decals in rows on the wall (four images
/// in turn, each turned its own way), the camera square to the wall.
fn wall_with(count: usize) -> Value {
    let mut json = example();
    let entities = json["entities"].as_array_mut().unwrap();
    entities.retain(|e| e["components"].get("Decal").is_none());
    let camera = &mut entities[0]["components"];
    camera["Transform"]["translation"] = json!({"x": 0.0, "y": 1.75, "z": 4.6});
    camera["LookAt"]["target"] = json!({"x": 0.0, "y": 1.75, "z": -2.0});
    let images = [
        "assets/decals/hole.png",
        "assets/decals/scorch.png",
        "assets/decals/paint.png",
        "assets/decals/arrow.png",
    ];
    let columns = ((count as f32 * 2.0).sqrt().ceil() as usize).max(1);
    let rows = count.div_ceil(columns);
    for i in 0..count {
        let (c, r) = (i % columns, i / columns);
        let x = -3.6 + 7.2 * (c as f32 + 0.5) / columns as f32;
        let y = 0.2 + 3.1 * (r as f32 + 0.5) / rows as f32;
        // 90 degrees about X (onto the wall), then a turn about the wall's normal.
        let turn = (i as f32 * 0.7).sin() * 0.5;
        let (s, c2) = (std::f32::consts::FRAC_1_SQRT_2, std::f32::consts::FRAC_1_SQRT_2);
        let (ts, tc) = turn.sin_cos();
        let q = [tc * s, ts * s, ts * c2, tc * c2];
        let size = 0.28 + 0.12 * ((i * 7 % 5) as f32 / 4.0);
        entities.push(entity(
            1000 + i as u64,
            &format!("mark {i}"),
            json!({
                "Decal": decal(images[i % images.len()], size, 0.4),
                "Transform": transform([x, y, -1.85], q, [1.0, 1.0, 1.0]),
            }),
        ));
    }
    json
}

#[test]
fn the_example_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let (pixels, stats) = render(&gpu, &example(), SIZE);
    assert_eq!(stats.decal_overflow, 0, "{stats:?}");
    assert_eq!(stats.decals, 13, "{stats:?}");
    check_reference(&gpu, "decals", &pixels);
}

/// The package's proof: a wall with 200 decals, every one drawn, none dropped.
#[test]
fn a_wall_with_200_decals_matches_its_reference() {
    let Some(gpu) = gpu() else { return };
    let (pixels, stats) = render(&gpu, &wall_with(200), SIZE);
    assert_eq!(stats.decals, 200, "{stats:?}");
    assert_eq!(stats.decal_overflow, 0, "{stats:?}");
    check_reference(&gpu, "decals-wall-200", &pixels);
    // The marks change the wall: against the bare wall most of it differs.
    let (bare, _) = render(&gpu, &wall_with(0), SIZE);
    let changed = pixels
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bare.as_chunks::<4>().0)
        .filter(|(a, b)| a[..3].iter().zip(&b[..3]).any(|(x, y)| x.abs_diff(*y) > 8))
        .count();
    assert!(
        changed > (SIZE.0 * SIZE.1 / 12) as usize,
        "{changed} pixels changed"
    );
}

/// A cube inside a decal's box, seen from straight above: with `RefuseDecals` its top is
/// drawn exactly as with no decal at all; without, the mark lands on it. The floor around
/// it is marked either way.
#[test]
fn decals_do_not_land_on_entities_that_refuse_them() {
    let Some(gpu) = gpu() else { return };
    let scene = |with_decal: bool, refuse: bool| {
        let mut cube = json!({
            "Model": {"asset": "primitive:cube"},
            "Material": {"base_color": {"r": 0.8, "g": 0.8, "b": 0.8, "a": 1.0}, "metallic": 0.0, "roughness": 0.8},
            "Transform": transform([0.0, 0.25, 0.0], [0.0, 0.0, 0.0, 1.0], [0.5, 0.5, 0.5]),
        });
        if refuse {
            cube["RefuseDecals"] = json!({});
        }
        let mut entities = vec![
            entity(
                1,
                "camera",
                json!({
                    "Camera": {"clear_color": {"r": 0.0, "g": 0.0, "b": 0.0, "a": 1.0},
                        "projection": {"Perspective": {"far": 20.0, "fov_y_degrees": 40.0, "near": 0.1}}},
                    "LookAt": {"target": {"x": 0.0, "y": 0.0, "z": 0.0}, "up": {"x": 0.0, "y": 0.0, "z": -1.0}},
                    "Transform": transform([0.0, 4.0, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0]),
                }),
            ),
            entity(
                2,
                "sun",
                json!({"DirectionalLight": {"color": {"r": 1.0, "g": 1.0, "b": 1.0, "a": 1.0},
                    "direction": {"x": 0.0, "y": -1.0, "z": 0.0}, "illuminance": 1.0}}),
            ),
            entity(
                3,
                "floor",
                json!({
                    "Model": {"asset": "primitive:plane"},
                    "Material": {"base_color": {"r": 0.8, "g": 0.8, "b": 0.8, "a": 1.0}, "metallic": 0.0, "roughness": 0.8},
                    "Transform": transform([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0], [6.0, 1.0, 6.0]),
                }),
            ),
            entity(4, "cube", cube),
        ];
        if with_decal {
            entities.push(entity(
                5,
                "paint",
                json!({
                    "Decal": {"image": "builtin:white", "size": {"x": 2.0, "y": 2.0}, "depth": 2.0,
                        "opacity": 1.0, "fade_seconds": 0.0, "start_tick": 0},
                    "DecalSurface": {"normal_image": "", "roughness": -1.0},
                    "Transform": transform([0.0, 0.25, 0.0], [0.0, 0.0, 0.0, 1.0], [1.0, 1.0, 1.0]),
                }),
            ));
        }
        json!({"format": "marionette.scene", "version": 1, "entities": entities})
    };
    let size = (200, 200);
    // A white decal on a grey surface brightens it.
    let (plain, _) = render(&gpu, &scene(false, true), size);
    let (refused, stats) = render(&gpu, &scene(true, true), size);
    let (marked, _) = render(&gpu, &scene(true, false), size);
    assert_eq!(stats.decals, 1, "{stats:?}");
    let at = |p: &[u8], x: u32, y: u32| {
        let i = ((y * size.0 + x) * 4) as usize;
        [p[i], p[i + 1], p[i + 2]]
    };
    // The cube's top fills the middle of the picture; the floor shows a little off it.
    let (top, floor) = ((100, 100), (100, 100 + 45));
    assert_eq!(
        at(&refused, top.0, top.1),
        at(&plain, top.0, top.1),
        "a refusing top stays as it was"
    );
    assert!(
        at(&marked, top.0, top.1)[0] > at(&plain, top.0, top.1)[0] + 10,
        "the mark lands on a top that does not refuse"
    );
    assert!(
        at(&refused, floor.0, floor.1)[0] > at(&plain, floor.0, floor.1)[0] + 10,
        "the floor is marked"
    );
}

/// Half render scale and both eyes in one pass draw the same marks.
#[test]
fn render_scale_and_both_eyes_draw_the_same_decals() {
    let Some(gpu) = gpu() else { return };
    let mut half = example();
    half["resources"]["RenderScale"] = json!({"scale": 0.5, "sharpness": 0.0});
    let (scaled, stats) = render(&gpu, &half, SIZE);
    assert_eq!(stats.decals, 13, "{stats:?}");
    let (full, _) = render(&gpu, &example(), SIZE);
    let d = diff(&scaled, &full, 24);
    assert!(d.over_threshold < 0.1, "half scale strays: {d:?}");
    let s = sim(&example());
    let frame = extract(&s.world);
    let mut pictures = Vec::new();
    for single in [false, true] {
        let mut off = Offscreen::new(&gpu, SIZE.0 / 2, SIZE.1, 4, repo().join("examples"));
        if !off.set_single_pass_stereo(&gpu, single) && single {
            eprintln!("skipping the multiview half: none on {}", gpu.describe());
            return;
        }
        let stats = off.render_eyes(&gpu, &frame, None, 2, 0.064).unwrap();
        assert_eq!(stats.decals, 13, "{stats:?}");
        pictures.push(off.read_pixels(&gpu).unwrap());
    }
    let d = diff(&pictures[0], &pictures[1], REFERENCE_THRESHOLD);
    assert!(d.max <= 2, "single-pass stereo decals differ: {d:?}");
}

/// A scene without decals draws exactly what it drew before: no grid, no lists, no flag.
#[test]
fn without_decals_nothing_changes() {
    let Some(gpu) = gpu() else { return };
    let json = wall_with(0);
    let (_, stats) = render(&gpu, &json, SIZE);
    assert_eq!((stats.decals, stats.decal_overflow), (0, 0));
}
