//! Far views on a round world (package WLD-13, round part; decision 0756) with the whole
//! engine: a planet of 20.4 km radius whose six faces are 16 by 16 cells of 2 km, on tiled
//! round ground, with towers standing out of every face, cut and baked by `world_cells_bake`
//! with `far`. Only the cells round one anchor are loaded; the rest of the planet is drawn
//! from stand-ins bent onto the sphere: the whole planet from a high view in under 100 draws,
//! nothing behind the horizon from a low one. A tower changed in a live cell comes back in
//! its rebuilt stand-in once the cell leaves, and a view inside the loaded cells draws the
//! same pixels with and without `FarViews`.
//!
//! The drawn tests are skipped without a GPU unless SPROUTYARD_REQUIRE_GPU=1;
//! SPROUTYARD_UPDATE_REFERENCES=1 rewrites `examples/reference/far-views-round-{high,low}.png`.

use engine_agent::Agent;
use engine_cells::{FarRuntime, InCell, StreamAnchor, WorldCellState};
use engine_core::Sim;
use engine_core::builtin::Position;
use engine_core::mesh::GameMeshes;
use engine_core::round::Sphere;
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Transform};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const CELL_M: f64 = 2000.0;
const FACE_CELLS: i64 = 16;
/// A face is 32 km, a quarter great circle of this radius.
const RADIUS: f64 = 32_000.0 * 2.0 / std::f64::consts::PI;

fn sphere() -> Sphere {
    Sphere::new(RADIUS, FACE_CELLS as f64 * CELL_M)
}

/// The anchor: the middle of a 4 by 4 group near the middle of face 2 (+Y).
fn start() -> [f64; 3] {
    sphere().point_at(2, 18_000.0, 18_000.0, 0.0)
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// The rotation that turns +Y to unit direction `d` (shortest arc), as x, y, z, w.
fn up_to(d: [f64; 3]) -> [f64; 4] {
    // Y x d = (d.z, 0, -d.x); the half-angle quaternion is (Y x d, 1 + Y . d), normalised.
    let q = [d[2], 0.0, -d[0], 1.0 + d[1]];
    let len = q.iter().map(|v| v * v).sum::<f64>().sqrt();
    if len < 1e-9 {
        return [1.0, 0.0, 0.0, 0.0];
    }
    q.map(|v| v / len)
}

fn transform(at: [f64; 3], rot: [f64; 4], scale: [f64; 3]) -> Value {
    json!({
        "translation": {"x": at[0], "y": at[1], "z": at[2]},
        "rotation": {"x": rot[0], "y": rot[1], "z": rot[2], "w": rot[3]},
        "scale": {"x": scale[0], "y": scale[1], "z": scale[2]},
    })
}

/// Where each view's camera is and what it looks at.
fn view(name: &str) -> ([f64; 3], [f64; 3]) {
    let s = sphere();
    match name {
        // 50 km from the centre, the whole planet in view.
        "high" => ([18_000.0, 34_000.0, 44_000.0], [0.0, 0.0, 0.0]),
        // 2.5 km above the ground, looking along it past the loaded cells to the horizon.
        "low" => (
            s.point_at(2, 16_000.0, 24_000.0, 2500.0),
            s.point_at(2, 18_000.0, 2_000.0, 0.0),
        ),
        // 600 m up at the anchor, and 1 km from it, looking along the ground past the loaded
        // cells (WLD-21).
        "at" => (
            s.point_at(2, 18_000.0, 18_000.0, 600.0),
            s.point_at(2, 29_000.0, 18_000.0, 0.0),
        ),
        "away" => (
            s.point_at(2, 19_000.0, 18_000.0, 600.0),
            s.point_at(2, 30_000.0, 18_000.0, 0.0),
        ),
        // Straight down at the anchor from 600 m: everything in view is loaded.
        _ => {
            let a = start();
            ([0, 1, 2].map(|k| a[k] + a[k] / RADIUS * 600.0), a)
        }
    }
}

/// A camera hung on the anchor, its up the anchor's; the "at" and "away" cameras stand on
/// their own (the cut keeps cameras in the main scene, WLD-21).
fn camera(name: &str) -> Value {
    let (at, target) = view(name);
    let a = start();
    if name == "at" || name == "away" {
        let up = at.map(|v| v / RADIUS);
        return json!({"id": 2, "name": "camera", "components": {
            "Camera": {
                "projection": {"Perspective": {"fov_y_degrees": 55.0, "near": 5.0, "far": 200000.0}},
                "clear_color": {"r": 0.02, "g": 0.02, "b": 0.05, "a": 1.0},
            },
            "Transform": transform(at, [0.0, 0.0, 0.0, 1.0], [1.0; 3]),
            "LookAt": {"target": {"x": target[0], "y": target[1], "z": target[2]}, "up": {"x": up[0], "y": up[1], "z": up[2]}},
        }});
    }
    let local = [at[0] - a[0], at[1] - a[1], at[2] - a[2]];
    let up = if name == "high" {
        [0.0, 1.0, 0.0]
    } else {
        a.map(|v| v / RADIUS)
    };
    json!({"id": 2, "name": "camera", "components": {
        "ChildOf": {"parent": 1, "translation": {"x": local[0], "y": local[1], "z": local[2]},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}},
        "Camera": {
            "projection": {"Perspective": {"fov_y_degrees": 55.0, "near": 5.0, "far": 200000.0}},
            "clear_color": {"r": 0.02, "g": 0.02, "b": 0.05, "a": 1.0},
        },
        "Transform": transform(at, [0.0, 0.0, 0.0, 1.0], [1.0; 3]),
        "LookAt": {"target": {"x": target[0], "y": target[1], "z": target[2]}, "up": {"x": up[0], "y": up[1], "z": up[2]}},
    }})
}

/// Writes the uncut planet into `dir/world.scene.json`: an anchor, a camera, a sun, the round
/// tiled ground and a 4 by 4 grid of towers on every face.
fn write_world(dir: &Path, view_name: &str) {
    let a = start();
    let mut entities = vec![
        json!({"id": 1, "name": "anchor", "components": {
            "Position": {"x": a[0], "y": a[1], "z": a[2]},
            "StreamAnchor": {"radius": 4000.0, "keep": 1000.0},
        }}),
        camera(view_name),
        json!({"id": 3, "name": "sun", "components": {
            "DirectionalLight": {"color": {"r": 1.0, "g": 0.95, "b": 0.85, "a": 1.0},
                "direction": {"x": -0.5, "y": -0.6, "z": -0.6}, "illuminance": 1.4},
        }}),
        json!({"id": 4, "name": "planet", "components": {
            "RoundWorld": {"radius_m": RADIUS, "face_cells": FACE_CELLS},
            "Transform": transform([0.0; 3], [0.0, 0.0, 0.0, 1.0], [1.0; 3]),
            "TerrainTiles": {
                "folder": "", "tiles_x": 48, "tiles_z": 8, "tile_cells": 64, "cell_mm": 62500,
                "step_mm": 50, "follow_cells": true, "loaded": [], "edited": [],
                "noise": {"kind": 1, "seed": 7, "octaves": 4, "wavelength_m": 6000.0, "amplitude_m": 250.0},
                "layers": [
                    {"texture": "", "color": {"r": 0.22, "g": 0.38, "b": 0.14, "a": 1.0}, "roughness": 0.95, "tiling_m": 50.0, "numbers": []},
                ],
            },
        }}),
    ];
    let s = sphere();
    let mut id = 10;
    for face in 0..6 {
        for i in 0..4 {
            for j in 0..4 {
                let (fs, ft) = (i as f64 * 8000.0 + 3100.0, j as f64 * 8000.0 + 2900.0);
                let h = 1200.0 + ((face * 5 + i * 7 + j * 13) % 9) as f64 * 220.0;
                let c = ((face + i * 3 + j * 5) % 4) as f64 / 4.0;
                let d = s.dir_at(face, fs, ft);
                let at = s.point_at(face, fs, ft, h / 2.0 - 300.0);
                entities.push(json!({"id": id, "name": "tower", "components": {
                    "Model": {"asset": "primitive:cube"},
                    "Material": {"base_color": {"r": 0.55 + 0.4 * c, "g": 0.5, "b": 0.75 - 0.4 * c, "a": 1.0},
                        "metallic": 0.0, "roughness": 0.7},
                    "Transform": transform(at, up_to(d), [500.0, h, 500.0]),
                }}));
                id += 1;
            }
        }
    }
    let scene = json!({
        "format": "marionette.scene",
        "version": 1,
        "resources": {
            "FixedStep": {"dt": 1.0 / 60.0},
            "AmbientLight": {"color": {"r": 0.6, "g": 0.7, "b": 0.9, "a": 1.0}, "intensity": 0.35},
            "PhysicsSettings": {"gravity": {"x": 0.0, "y": 0.0, "z": 0.0}, "mode": "Dim3"},
            "WorldCells": {"folder": "cells", "cell_m": CELL_M, "bands": [CELL_M], "lead": 2, "per_tick": 2000},
        },
        "entities": entities,
    });
    std::fs::write(
        dir.join("world.scene.json"),
        serde_json::to_string(&scene).unwrap(),
    )
    .unwrap();
}

/// A baked planet in a fresh folder, as the operation leaves it.
fn baked(view_name: &str) -> (engine_host::TempDir, Value) {
    let dir = engine_host::temp_dir("far-views-round").unwrap();
    write_world(dir.path(), view_name);
    let mut agent = Agent::new(dir.path(), false);
    let out = call(
        &mut agent,
        "world_cells_bake",
        json!({"scene": "world.scene.json", "cell_m": CELL_M, "far": true}),
    );
    (dir, out)
}

/// Runs the draw hooks from `eye` as a frame does; returns the stand-ins drawn.
fn frame(sim: &mut Sim, eye: [f64; 3]) -> Vec<BulkDraw> {
    let hooks = sim.world.resource::<BulkDrawHooks>().clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: Some(eye.map(|v| v as f32)),
        forward: Some([0.0, -0.5, -0.86]),
    };
    let mut out = Vec::new();
    for h in &hooks.0 {
        h(&sim.world, &ctx, &mut out);
    }
    out.retain(|d| d.asset.starts_with("mesh:far/"));
    out
}

/// Face of a drawn stand-in, from its name `mesh:far/<level>/<x>_<z>`.
fn face_of(d: &BulkDraw) -> i64 {
    let rest = d.asset.trim_start_matches("mesh:far/");
    let (level, key) = rest.split_once('/').unwrap();
    let span = [1, 4, 16][level.parse::<usize>().unwrap()];
    let x: i64 = key.split_once('_').unwrap().0.parse().unwrap();
    x * span / FACE_CELLS
}

#[test]
fn the_round_bake_cuts_by_face_and_covers_the_planet() {
    let (_dir, out) = baked("high");
    // Every tower stands in a cell of its own face.
    assert_eq!(out["moved"], 96, "{out}");
    let far = &out["far"];
    // 6 faces of 16 by 16 cells, of 4 by 4 groups, and one 16 by 16 group each.
    assert_eq!(far["written"], json!([1536, 96, 6]), "{out}");
    assert_eq!(far["ground_cells"], 1536);
    assert!(far.get("ground_skipped").is_none(), "{out}");
}

#[test]
fn the_whole_planet_shows_in_few_draws_and_the_far_side_hides() {
    let (dir, _) = baked("high");
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    let (eye, _) = view("high");
    frame(&mut sim, eye);
    sim.step();
    let started = std::time::Instant::now();
    let draws = frame(&mut sim, eye);
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let stats = sim.world.resource::<FarRuntime>().stats();
    eprintln!("high view: {stats:?}, hook {ms:.3} ms (this build)");
    assert!(draws.len() < 100, "{} draws: {stats:?}", draws.len());
    assert_eq!(stats.waiting, 0);
    // Faces turned toward the eye are drawn (+X, +Y and +Z), each from its own stand-ins.
    let mut faces: Vec<i64> = draws.iter().map(face_of).collect();
    faces.sort_unstable();
    faces.dedup();
    for f in [0, 2, 4] {
        assert!(faces.contains(&f), "face {f} not drawn: {faces:?}");
    }
    // Each draw is placed on the sphere: its origin is the planet's radius from the centre.
    for d in &draws {
        let t = d.transforms[0];
        let r = (f64::from(t[9]).powi(2) + f64::from(t[10]).powi(2) + f64::from(t[11]).powi(2)).sqrt();
        assert!((r - RADIUS).abs() < 1.0, "{} at {r}", d.asset);
    }
    // No stand-in over a live cell.
    let live: Vec<(i32, i32)> = sim
        .world
        .resource::<WorldCellState>()
        .live
        .iter()
        .map(|c| (c.x, c.z))
        .collect();
    assert!(!live.is_empty());
    for d in &draws {
        if let Some(rest) = d.asset.strip_prefix("mesh:far/0/") {
            let (x, z) = rest.split_once('_').unwrap();
            let c = (x.parse::<i32>().unwrap(), z.parse::<i32>().unwrap());
            assert!(!live.contains(&c), "a stand-in over live cell {c:?}");
        }
    }
    assert_eq!(frame(&mut sim, eye), draws, "the same view picks the same draws");
    // From 2.5 km up the planet's far side is behind the horizon: nothing of face 3 (-Y,
    // straight below the anchor's face) is drawn.
    let (low, _) = view("low");
    frame(&mut sim, low);
    sim.step();
    let near = frame(&mut sim, low);
    let stats = sim.world.resource::<FarRuntime>().stats();
    eprintln!("low view: {stats:?}");
    assert!(!near.is_empty());
    assert!(near.iter().all(|d| face_of(d) != 3), "the far side was drawn");
    // Most draws are the cells round the eye: groups split within `detail` times their side.
    assert!(near.len() < 200, "{} draws low", near.len());
}

#[test]
fn a_changed_tower_comes_back_in_its_rebuilt_stand_in() {
    let (dir, _) = baked("low");
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    // A tower in a live cell grows to 6 km along its own up.
    let mut q = sim.world.query::<(&InCell, &mut Transform)>();
    let mut grown = None;
    for (c, mut t) in q.iter_mut(&mut sim.world) {
        if grown.is_none() && t.scale.y > 100.0 {
            let p = t.translation;
            let len = (p.x * p.x + p.y * p.y + p.z * p.z).sqrt();
            let k = (3000.0 - t.scale.y / 2.0) / len;
            t.translation.x += p.x * k;
            t.translation.y += p.y * k;
            t.translation.z += p.z * k;
            t.scale.y = 6000.0;
            grown = Some((c.x, c.z));
        }
    }
    let here = grown.expect("no tower in a live cell");
    // The anchor goes to the middle of face 0 (+X): the cell leaves and is rebuilt.
    let away = sphere().point_at(0, 16_000.0, 16_000.0, 0.0);
    let mut q = sim.world.query::<(&StreamAnchor, &mut Position)>();
    for (_, mut p) in q.iter_mut(&mut sim.world) {
        (p.x, p.y, p.z) = (away[0] as f32, away[1] as f32, away[2] as f32);
    }
    for _ in 0..5 {
        sim.step();
    }
    let (eye, _) = view("high");
    frame(&mut sim, eye);
    let rt = sim.world.resource::<FarRuntime>();
    assert!(rt.is_rebuilt(here), "{here:?}: {:?}", rt.stats());
    let origin = |c: (i32, i32)| {
        let (f, i) = engine_core::round::strip_face(i64::from(c.0), FACE_CELLS).unwrap();
        sphere().point_at(f, i as f64 * CELL_M, f64::from(c.1) * CELL_M, 0.0)
    };
    let highest = |m: &engine_core::mesh::GameMesh| {
        let o = origin(here);
        m.positions
            .iter()
            .map(|p| {
                let v = [0, 1, 2].map(|k| f64::from(p[k]) + o[k]);
                (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() - RADIUS
            })
            .fold(f64::MIN, f64::max)
    };
    let meshes = sim.world.resource::<GameMeshes>();
    let rebuilt = highest(meshes.get(&format!("far/r/{}_{}", here.0, here.1)).unwrap());
    let bytes = std::fs::read(dir.path().join(format!("cells/far/0_{}_{}.far", here.0, here.1))).unwrap();
    let baked = highest(&engine_cells::far::decode(&bytes).unwrap().1);
    assert!(
        rebuilt > 5500.0 && baked < 3200.0,
        "rebuilt {rebuilt}, baked {baked}"
    );
}

fn gpu_or_skip() -> bool {
    if let Err(e) = engine_render::Gpu::headless() {
        assert!(
            std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1"),
            "GPU required but unavailable: {e}"
        );
        eprintln!("skipping GPU test: {e}");
        return false;
    }
    true
}

fn shot(dir: &Path, ticks: u64) -> engine_render::assets::Image {
    let out = dir.join("shot.png");
    let mut agent = Agent::new(dir, false);
    call(
        &mut agent,
        "observe_screenshot",
        json!({"scene": "world.scene.json", "seed": 1, "ticks": ticks, "size": "640x360",
               "out": out.to_string_lossy()}),
    );
    engine_render::assets::decode_png(&std::fs::read(&out).unwrap()).unwrap()
}

fn matches_reference(pixels: &engine_render::assets::Image, name: &str) {
    use engine_render::compare::{REFERENCE_THRESHOLD, diff, within_reference_tolerance};
    let reference = repo().join("examples/reference").join(name);
    if std::env::var("SPROUTYARD_UPDATE_REFERENCES").as_deref() == Ok("1") {
        let png = engine_render::assets::encode_png(pixels.width, pixels.height, &pixels.rgba);
        std::fs::write(&reference, png).unwrap();
    }
    let expected = engine_render::assets::decode_png(&std::fs::read(&reference).unwrap()).unwrap();
    assert_eq!((pixels.width, pixels.height), (expected.width, expected.height));
    let d = diff(&pixels.rgba, &expected.rgba, REFERENCE_THRESHOLD);
    assert!(within_reference_tolerance(&d), "{name}: {d:?}");
}

/// The whole planet from 50 km and the horizon from 2.5 km match their references.
#[test]
fn round_far_views_match_their_reference_images() {
    if !gpu_or_skip() {
        return;
    }
    let (dir, _) = baked("high");
    matches_reference(&shot(dir.path(), 10), "far-views-round-high.png");
    let (dir, _) = baked("low");
    matches_reference(&shot(dir.path(), 10), "far-views-round-low.png");
}

/// A view inside the loaded cells draws the same pixels with stand-ins on and off.
#[test]
fn inside_the_loaded_cells_round_frames_are_pixel_equal() {
    if !gpu_or_skip() {
        return;
    }
    let (dir, _) = baked("down");
    let with = shot(dir.path(), 10);
    std::fs::remove_dir_all(dir.path().join("cells/far")).unwrap();
    let without = shot(dir.path(), 10);
    assert_eq!((with.width, with.height), (without.width, without.height));
    let differ = with
        .rgba
        .iter()
        .zip(&without.rgba)
        .filter(|(a, b)| a != b)
        .count();
    assert_eq!(differ, 0, "{differ} bytes differ");
}

/// Cells of face 2 within 12 km of `eye` on the ground that neither a live cell nor a drawn
/// stand-in covers: holes.
fn holes(sim: &mut Sim, eye: [f64; 3]) -> Vec<(i32, i32)> {
    frame(sim, eye);
    sim.step();
    let draws = frame(sim, eye);
    let mut covered: std::collections::BTreeSet<(i32, i32)> = sim
        .world
        .resource::<WorldCellState>()
        .live
        .iter()
        .map(|c| (c.x, c.z))
        .collect();
    for d in &draws {
        let rest = d.asset.trim_start_matches("mesh:far/");
        let (level, key) = rest.split_once('/').unwrap();
        let span = [1, 4, 16][level.parse::<usize>().unwrap()];
        let (x, z) = key.split_once('_').unwrap();
        let (x, z): (i32, i32) = (x.parse().unwrap(), z.parse().unwrap());
        for dx in 0..span {
            for dz in 0..span {
                covered.insert((x * span + dx, z * span + dz));
            }
        }
    }
    let s = sphere();
    let mut out = Vec::new();
    for i in 0..16 {
        for j in 0..16 {
            let c = s.point_at(
                2,
                f64::from(i) * CELL_M + 1000.0,
                f64::from(j) * CELL_M + 1000.0,
                0.0,
            );
            let d = (0..3).map(|k| (c[k] - eye[k]).powi(2)).sum::<f64>().sqrt();
            if d < 12_000.0 && !covered.contains(&(32 + i, j)) {
                out.push((32 + i, j));
            }
        }
    }
    out
}

/// A camera 1 km (and 8 km) from the anchor sees the ground round it whole, as one at the
/// anchor does: the stand-ins are picked from the eye that draws, and the cut keeps a camera
/// standing on its own in the main scene; its view matches a reference image (WLD-21).
#[test]
fn a_camera_away_from_the_anchor_sees_no_holes() {
    let (dir, out) = baked("away");
    assert_eq!(out["moved"], 96, "the camera stays in the main scene: {out}");
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    let s = sphere();
    for eye in [
        view("at").0,
        view("away").0,
        s.point_at(2, 26_000.0, 18_000.0, 600.0),
    ] {
        assert_eq!(holes(&mut sim, eye), [], "from {eye:?}");
    }
    if gpu_or_skip() {
        matches_reference(&shot(dir.path(), 10), "far-views-round-away.png");
    }
}
