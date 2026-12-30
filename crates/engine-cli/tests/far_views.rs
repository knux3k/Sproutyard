//! Far views (package WLD-13, decision 0448) with the whole engine: a 100 km world of 4 km
//! cells on tiled ground (25 by 25 tiles of 4 km) with towers everywhere, cut and baked by
//! `world_cells_bake` with `far`. Only the cells round one anchor are loaded; the rest of the
//! world is drawn from stand-ins: under 100 draws from a high view, groups far out, cells near.
//! A cell that goes live fades its stand-in out; a tower changed in a live cell and ground
//! raised in one come back in the rebuilt stand-ins once those cells leave; and a view inside
//! the loaded cells draws the same pixels with and without `FarViews`.
//!
//! The drawn tests are skipped without a GPU unless SPROUTYARD_REQUIRE_GPU=1;
//! SPROUTYARD_UPDATE_REFERENCES=1 rewrites the three reference images
//! `examples/reference/far-views-{high,near,fade}.png`.

use bevy_ecs::prelude::With;
use engine_agent::Agent;
use engine_cells::{FarRuntime, FarViews, InCell, StreamAnchor, WorldCellState};
use engine_core::Sim;
use engine_core::builtin::Position;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode};
use engine_core::hierarchy::ChildOf;
use engine_core::mesh::GameMeshes;
use engine_core::spatial::{BulkDraw, BulkDrawContext, BulkDrawHooks, Camera, Transform};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const WORLD_M: f32 = 100_000.0;
const CELL_M: f32 = 4000.0;
/// Where the anchor starts: the middle of a 4 by 4 group of cells near the world's middle, so
/// its loaded cells split one group.
const START: [f32; 2] = [56_000.0, 56_000.0];

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn transform(at: [f32; 3], scale: [f32; 3]) -> Value {
    json!({
        "translation": {"x": at[0], "y": at[1], "z": at[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": scale[0], "y": scale[1], "z": scale[2]},
    })
}

/// A camera at `at` looking at `target`, hung on the anchor so the bake keeps it in the main
/// scene.
fn camera(id: u64, at: [f32; 3], target: [f32; 3]) -> Value {
    let local = [at[0] - START[0], at[1], at[2] - START[1]];
    json!({"id": id, "name": "camera", "components": {
        "ChildOf": {"parent": 1, "translation": {"x": local[0], "y": local[1], "z": local[2]},
            "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0}, "scale": {"x": 1.0, "y": 1.0, "z": 1.0}},
        "Camera": {
            "projection": {"Perspective": {"fov_y_degrees": 55.0, "near": 5.0, "far": 200000.0}},
            "clear_color": {"r": 0.55, "g": 0.68, "b": 0.85, "a": 1.0},
        },
        "Transform": transform(at, [1.0; 3]),
        "LookAt": {"target": {"x": target[0], "y": target[1], "z": target[2]}, "up": {"x": 0.0, "y": 1.0, "z": 0.0}},
    }})
}

/// Cameras: high over the middle looking across the world, near (2.5 km up at the loaded
/// cells' edge), and straight down at the anchor from 400 m (all inside the loaded cells).
fn cameras(view: &str) -> Value {
    let (s0, s1) = (START[0], START[1]);
    match view {
        "high" => camera(
            2,
            [s0, 22_000.0, s1 + 40_000.0],
            [s0 - 6000.0, 0.0, s1 - 36_000.0],
        ),
        "near" => camera(2, [s0, 2500.0, s1 + 6000.0], [s0, 0.0, s1 - 12_000.0]),
        _ => camera(2, [s0 + 1.0, 400.0, s1], [s0, 0.0, s1]),
    }
}

/// Writes the uncut world into `dir/world.scene.json`: an anchor, a camera, a sun, the tiled
/// ground and a tower every 2.5 km.
fn write_world(dir: &Path, view: &str, anchor_speed: f32) {
    let mut entities = vec![
        json!({"id": 1, "name": "anchor", "components": {
            "Position": {"x": START[0], "y": 0.0, "z": START[1]},
            // Toward where the cameras look (-Z), so new cells go live in view.
            "Velocity": {"x": 0.0, "y": 0.0, "z": -anchor_speed},
            "StreamAnchor": {"radius": 6000.0, "keep": 1000.0},
        }}),
        cameras(view),
        json!({"id": 3, "name": "sun", "components": {
            "DirectionalLight": {"color": {"r": 1.0, "g": 0.95, "b": 0.85, "a": 1.0},
                "direction": {"x": -0.4, "y": -0.6, "z": -0.7}, "illuminance": 1.4},
        }}),
        json!({"id": 4, "name": "ground", "components": {
            "TerrainTiles": {
                "folder": "", "tiles_x": 25, "tiles_z": 25, "tile_cells": 64, "cell_mm": 62500,
                "step_mm": 50, "follow_cells": true, "loaded": [], "edited": [],
                "noise": {"kind": 1, "seed": 7, "octaves": 4, "wavelength_m": 30000.0, "amplitude_m": 300.0},
                "layers": [
                    {"texture": "", "color": {"r": 0.22, "g": 0.38, "b": 0.14, "a": 1.0}, "roughness": 0.95, "tiling_m": 50.0, "numbers": []},
                ],
            },
        }}),
    ];
    let mut id = 10;
    let step = 2500.0;
    let n = (WORLD_M / step) as i32;
    for i in 0..n {
        for j in 0..n {
            let (x, z) = (i as f32 * step + 600.0, j as f32 * step + 900.0);
            let h = 400.0 + ((i * 7 + j * 13) % 9) as f32 * 110.0;
            let c = ((i * 3 + j * 5) % 4) as f32 / 4.0;
            entities.push(json!({"id": id, "name": "tower", "components": {
                "Model": {"asset": "primitive:cube"},
                "Material": {"base_color": {"r": 0.55 + 0.4 * c, "g": 0.5, "b": 0.75 - 0.4 * c, "a": 1.0},
                    "metallic": 0.0, "roughness": 0.7},
                "Transform": transform([x, -300.0 + h / 2.0, z], [180.0, h, 180.0]),
            }}));
            id += 1;
        }
    }
    let scene = json!({
        "format": "marionette.scene",
        "version": 1,
        "resources": {
            "FixedStep": {"dt": 1.0 / 60.0},
            "AmbientLight": {"color": {"r": 0.6, "g": 0.7, "b": 0.9, "a": 1.0}, "intensity": 0.35},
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

/// A baked world in a fresh folder, as the operation leaves it.
fn baked(view: &str, anchor_speed: f32) -> (engine_host::TempDir, Value) {
    let dir = engine_host::temp_dir("far-views").unwrap();
    write_world(dir.path(), view, anchor_speed);
    let mut agent = Agent::new(dir.path(), false);
    let out = call(
        &mut agent,
        "world_cells_bake",
        json!({"scene": "world.scene.json", "cell_m": CELL_M, "far": true}),
    );
    (dir, out)
}

/// Runs the draw hooks from `eye` as a frame does; returns the stand-ins drawn. What the hook
/// wanted and had not is read in the next tick.
fn frame(sim: &mut Sim, eye: [f32; 3]) -> Vec<BulkDraw> {
    let hooks = sim.world.resource::<BulkDrawHooks>().clone();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: Some(eye),
        forward: Some([0.0, -0.5, -0.86]),
    };
    let mut out = Vec::new();
    for h in &hooks.0 {
        h(&sim.world, &ctx, &mut out);
    }
    out.retain(|d| d.asset.starts_with("mesh:far/"));
    out
}

#[test]
fn the_bake_writes_cells_and_groups_with_ground() {
    let (_dir, out) = baked("high", 0.0);
    let far = &out["far"];
    // 25 by 25 cells of ground, 7 by 7 groups of 4, 2 by 2 groups of 16.
    assert_eq!(far["written"], json!([625, 49, 4]), "{out}");
    assert_eq!(far["ground_cells"], 625);
    assert_eq!(far["added_far_views"], true);
    assert!(far.get("ground_skipped").is_none(), "{out}");
}

#[test]
fn a_high_view_draws_the_far_side_in_few_draws() {
    let (dir, _) = baked("high", 0.0);
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    let eye = [START[0], 22_000.0, START[1] + 40_000.0];
    frame(&mut sim, eye);
    sim.step();
    let started = std::time::Instant::now();
    let draws = frame(&mut sim, eye);
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let stats = sim.world.resource::<FarRuntime>().stats();
    eprintln!("far views: {stats:?}, frame {ms:.3} ms (this build)");
    assert!(draws.len() < 100, "{} draws: {stats:?}", draws.len());
    assert!(
        stats.drawn_per_level[2] > 0 || stats.drawn_per_level[1] > 0,
        "{stats:?}"
    );
    // The far side is drawn: some stand-in reaches the world's far edge in both directions.
    let reach = |k: usize| draws.iter().map(|d| d.transforms[0][k]).fold(f32::MAX, f32::min);
    assert!(
        reach(9) <= 0.0 && reach(11) <= 0.0,
        "nothing drawn at the far corner"
    );
    // No stand-in is drawn over a live cell (none is fading: they were live from the start).
    let live: Vec<(i32, i32)> = sim
        .world
        .resource::<WorldCellState>()
        .live
        .iter()
        .map(|c| (c.x, c.z))
        .collect();
    assert!(!live.is_empty());
    for d in &draws {
        let name = d.asset.trim_start_matches("mesh:far/");
        if let Some(rest) = name.strip_prefix("0/") {
            let (x, z) = rest.split_once('_').unwrap();
            let c = (x.parse::<i32>().unwrap(), z.parse::<i32>().unwrap());
            assert!(!live.contains(&c), "a stand-in over live cell {c:?}");
        }
        assert_eq!(d.material.unwrap().base_color.a, 1.0);
    }
    // The same view picks the same draws.
    let again = frame(&mut sim, eye);
    assert_eq!(again, draws);
    assert_eq!(sim.world.resource::<FarRuntime>().stats().waiting, 0);
}

#[test]
fn a_cell_going_live_fades_its_stand_in_out() {
    let (dir, _) = baked("near", 1000.0);
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    let eye = [START[0], 2500.0, START[1] + 6000.0];
    let fade = sim.world.resource::<FarViews>().fade_ticks;
    let mut seen = Vec::new();
    for _ in 0..240 {
        sim.step();
        frame(&mut sim, eye);
        let s = sim.world.resource::<FarRuntime>().stats();
        seen.push(s.fading);
    }
    // Cells drawn as stand-ins while they arrived at the start fade too; the walk's first new
    // cell comes later.
    let first = 40
        + seen[40..]
            .iter()
            .position(|f| *f > 0)
            .expect("no cell faded in four seconds");
    // A fade lasts `fade_ticks` and then the stand-in is gone.
    let len = seen[first..].iter().take_while(|f| **f > 0).count();
    assert_eq!(len as u32, fade, "{seen:?}");
    eprintln!("first fade at tick {}", first + 1);
}

#[test]
fn changed_cells_get_rebuilt_stand_ins() {
    let (dir, _) = baked("near", 0.0);
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    let here = (
        (START[0] / CELL_M).floor() as i32,
        (START[1] / CELL_M).floor() as i32,
    );
    // A tower of the anchor's cell grows to 3 km.
    let mut q = sim.world.query::<(&InCell, &mut Transform)>();
    let mut grown = 0;
    for (c, mut t) in q.iter_mut(&mut sim.world) {
        if (c.x, c.z) == here && grown == 0 && t.scale.y > 100.0 {
            t.scale.y = 3000.0;
            t.translation.y = 1200.0;
            grown += 1;
        }
    }
    assert_eq!(grown, 1);
    // Ground in the cell east of it rises by 200 m round a point.
    let east = (here.0 + 1, here.1);
    let access = *sim.world.resource::<GroundAccess>();
    let (gx, gz) = ((east.0 as f64 + 0.5) * 4000.0, (east.1 as f64 + 0.5) * 4000.0);
    let before = (access.height_at)(&sim.world, gx, gz).unwrap().0;
    for _ in 0..4 {
        let changed = (access.edit)(
            &mut sim.world,
            &GroundEdit {
                mode: GroundEditMode::Raise,
                x: gx,
                z: gz,
                radius: 900.0,
                amount: 1000,
                layer: 0,
                height: 0,
            },
        )
        .unwrap();
        assert!(changed > 0);
        sim.step();
    }
    let after = (access.height_at)(&sim.world, gx, gz).unwrap().0;
    assert!(after > before + 150.0, "{before} -> {after}");
    // The anchor goes 40 km away: both cells leave and their stand-ins are rebuilt.
    let mut q = sim.world.query::<(&StreamAnchor, &mut Position)>();
    for (_, mut p) in q.iter_mut(&mut sim.world) {
        p.x += 40_000.0;
    }
    for _ in 0..5 {
        sim.step();
    }
    let eye = [START[0], 3000.0, START[1]];
    frame(&mut sim, eye);
    let rt = sim.world.resource::<FarRuntime>();
    assert!(rt.is_rebuilt(here) && rt.is_rebuilt(east), "{:?}", rt.stats());
    assert!(
        sim.world
            .resource::<WorldCellState>()
            .stored
            .iter()
            .any(|s| (s.x, s.z) == here),
        "the changed cell is kept"
    );
    let meshes = sim.world.resource::<GameMeshes>();
    let top = |name: &str| meshes.get(name).unwrap().bounds().unwrap().1[1];
    let baked_top = |c: (i32, i32)| {
        let bytes = std::fs::read(dir.path().join(format!("cells/far/0_{}_{}.far", c.0, c.1))).unwrap();
        engine_cells::far::decode(&bytes).unwrap().1.bounds().unwrap().1[1]
    };
    assert!(top(&format!("far/r/{}_{}", here.0, here.1)) > 2600.0);
    assert!(baked_top(here) < 1500.0);
    // The raised ground: its highest point is about the raise above the baked one.
    let east_mesh = meshes.get(&format!("far/r/{}_{}", east.0, east.1)).unwrap();
    let ground_top = east_mesh.positions.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
    assert!(
        ground_top as f64 > after - 60.0,
        "rebuilt ground {ground_top}, edited {after}"
    );
    // The rebuilt cells are drawn as cells (their groups split).
    let draws = frame(&mut sim, eye);
    let names: Vec<&str> = draws.iter().map(|d| d.asset.as_str()).collect();
    assert!(
        names.contains(&format!("mesh:far/r/{}_{}", here.0, here.1).as_str()),
        "{names:?}"
    );
}

/// Visiting cells and leaving them again changes nothing, so no stand-in is made again. The
/// cells here are as large as the ground's tiles, where a read at the stand-in's point
/// spacing is answered from coarse heights that are not the ones the bake read.
#[test]
fn cells_left_untouched_are_not_rebuilt() {
    let (dir, _) = baked("near", 0.0);
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    let live = sim.world.resource::<WorldCellState>().live.len();
    assert!(live > 0);
    let mut q = sim.world.query::<(&StreamAnchor, &mut Position)>();
    for (_, mut p) in q.iter_mut(&mut sim.world) {
        p.x += 40_000.0;
    }
    for _ in 0..30 {
        sim.step();
    }
    let stats = sim.world.resource::<FarRuntime>().stats();
    assert_eq!((stats.rebuilt, stats.stale, stats.failed), (0, 0, 0), "{stats:?}");
}

fn walks(sim: &Sim) -> u64 {
    sim.world.resource::<FarRuntime>().walks()
}

/// Steps until a step walks no stand-ins, and panics if the walking never stops.
fn settle(sim: &mut Sim) {
    for _ in 0..200 {
        let before = walks(sim);
        sim.step();
        if walks(sim) == before {
            return;
        }
    }
    panic!("still walking: {:?}", sim.world.resource::<FarRuntime>().stats());
}

/// Runs one step after `change` and asserts that it walked, then that the walking stops.
fn walks_after(sim: &mut Sim, what: &str, change: impl FnOnce(&mut Sim)) {
    settle(sim);
    change(sim);
    let before = walks(sim);
    sim.step();
    assert!(walks(sim) > before, "no walk after {what}");
    settle(sim);
}

/// The step between ticks walks the stand-ins only when its choice can differ.
#[test]
fn a_world_is_walked_again_only_when_the_choice_can_differ() {
    let (dir, _) = baked("near", 0.0);
    let agent = Agent::new(dir.path(), true);
    let mut sim = agent.load_sim("world.scene.json", 1).unwrap();
    for _ in 0..60 {
        sim.step();
    }
    settle(&mut sim);
    let at_rest = walks(&sim);
    for _ in 0..100 {
        sim.step();
    }
    assert_eq!(walks(&sim), at_rest);

    // An eye that stays within an eighth of a cell of the walked one is not walked again, and
    // the walk has read everything a frame from there draws.
    let eye = [START[0], 2500.0, START[1] + 6000.0];
    let loaded = sim.world.resource::<FarRuntime>().stats().loaded;
    let near = 0.99 * CELL_M / 8.0;
    for axis in 0..3 {
        for step in [-near, near] {
            let mut from = eye;
            from[axis] += step;
            assert!(!frame(&mut sim, from).is_empty());
            sim.step();
        }
    }
    assert_eq!(walks(&sim), at_rest);
    assert_eq!(sim.world.resource::<FarRuntime>().stats().loaded, loaded);

    walks_after(&mut sim, "the eye moved", |sim| {
        // The camera hangs on the anchor, so its place on the anchor is what moves it.
        let mut q = sim.world.query_filtered::<&mut ChildOf, With<Camera>>();
        for mut c in q.iter_mut(&mut sim.world) {
            c.translation.x += 8000.0;
        }
    });
    walks_after(&mut sim, "a setting changed", |sim| {
        sim.world.resource_mut::<FarViews>().detail = 3.0;
    });
    walks_after(&mut sim, "cells loaded and unloaded", |sim| {
        let mut q = sim.world.query::<(&StreamAnchor, &mut Position)>();
        for (_, mut p) in q.iter_mut(&mut sim.world) {
            p.x += 12_000.0;
        }
    });
    // Dug ground is made into a stand-in when its cell leaves; that is a walk of its own.
    for _ in 0..60 {
        sim.step();
    }
    let access = *sim.world.resource::<GroundAccess>();
    let at = sim
        .world
        .query::<(&StreamAnchor, &Position)>()
        .single(&sim.world)
        .unwrap()
        .1;
    // The middle of the anchor's cell, so the stroke stays on loaded tiles.
    let middle = |v: f32| f64::from((v / CELL_M).floor() * CELL_M + CELL_M / 2.0);
    let edit = GroundEdit {
        mode: GroundEditMode::Raise,
        x: middle(at.x),
        z: middle(at.z),
        radius: 900.0,
        amount: 1000,
        layer: 0,
        height: 0,
    };
    (access.edit)(&mut sim.world, &edit).unwrap();
    walks_after(&mut sim, "dug cells left", |sim| {
        let mut q = sim.world.query::<(&StreamAnchor, &mut Position)>();
        for (_, mut p) in q.iter_mut(&mut sim.world) {
            p.x += 24_000.0;
        }
    });
    assert!(sim.world.resource::<FarRuntime>().stats().rebuilt > 0);

    // A restored save builds the drawing side anew, so it walks from the start.
    let snap = sim.save_state();
    sim.restore(&snap).unwrap();
    assert_eq!(walks(&sim), 0);
    sim.step();
    assert!(walks(&sim) > 0);
    settle(&mut sim);
    assert!(!frame(&mut sim, eye).is_empty());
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

/// The high and near views match their references; the near view while a cell fades too.
#[test]
fn far_views_match_their_reference_images() {
    if !gpu_or_skip() {
        return;
    }
    let (dir, _) = baked("high", 0.0);
    matches_reference(&shot(dir.path(), 10), "far-views-high.png");
    let (dir, _) = baked("near", 0.0);
    matches_reference(&shot(dir.path(), 10), "far-views-near.png");
    let (dir, _) = baked("near", 1000.0);
    // Ten ticks into the first fade (`a_cell_going_live_fades_its_stand_in_out` prints it).
    matches_reference(&shot(dir.path(), 132), "far-views-fade.png");
}

/// A view inside the loaded cells draws the same pixels with stand-ins on and off.
#[test]
fn inside_the_loaded_cells_frames_are_pixel_equal() {
    if !gpu_or_skip() {
        return;
    }
    let (dir, _) = baked("down", 0.0);
    let with = shot(dir.path(), 10);
    // Off: the same scene with no stand-ins to draw.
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
