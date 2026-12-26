//! Terrain in tiles (package WLD-9, decisions 0375 and 0376): tiles meet, a stroke across a
//! border writes both tiles, tiles follow world cells in the fixed step, a stroke on an
//! unloaded tile is refused, edits survive an unload, a snapshot and a save in parts.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode, GroundRead, NO_GROUND};
use engine_core::module::EventLog;
use engine_core::scene::{Scene, SceneId};
use engine_core::spatial::{BulkDrawContext, BulkDrawHooks, Transform};
use engine_terrain::tiles::{self, TerrainTiles};
use serde_json::{Value, json};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_cells::CellsModule),
    ])
}

fn at(t: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

fn tiled(n: u32, follow: bool, origin: [f32; 3]) -> Value {
    json!({
        "TerrainTiles": {
            "folder": "",
            "tiles_x": n, "tiles_z": n, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 7, "wavelength_m": 40.0, "amplitude_m": 6.0, "octaves": 4},
            "layers": [
                {"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": [12, -3]},
                {"texture": "", "color": {"r": 0.5, "g": 0.4, "b": 0.3, "a": 1.0}, "roughness": 0.8, "tiling_m": 2.0, "numbers": []}
            ],
            "follow_cells": follow,
            "loaded": [],
            "edited": []
        },
        "Transform": at(origin)
    })
}

fn ball(id: u64, p: [f32; 3]) -> Value {
    json!({"id": id, "components": {
        "RigidBody": {"kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 2.0, "gravity_scale": 1.0, "lock_rotations": false},
        "Collider": {"shape": {"Ball": {"radius": 0.25}}, "friction": 1.0, "restitution": 0.0, "density": 1.0, "sensor": false},
        "Transform": at(p)
    }})
}

/// A scene with the ground on entity 1, balls from 2, and optionally world cells of 64 m
/// with a walker anchor (the last entity, id 100).
fn scene(ground: Value, balls: &[[f32; 3]], walker: Option<([f32; 2], [f32; 2])>) -> String {
    let mut entities = vec![json!({"id": 1, "name": "ground", "components": ground})];
    for (i, b) in balls.iter().enumerate() {
        entities.push(ball(2 + i as u64, *b));
    }
    let mut resources = json!({
        "FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": -9.81, "z": 0.0}}
    });
    if let Some((p, v)) = walker {
        resources["WorldCells"] =
            json!({"folder": "cells", "cell_m": 64.0, "bands": [100.0], "lead": 2, "per_tick": 50});
        entities.push(json!({"id": 100, "name": "walker", "components": {
            "Position": {"x": p[0], "y": 0.0, "z": p[1]},
            "Velocity": {"x": v[0], "y": 0.0, "z": v[1]},
            "StreamAnchor": {"radius": 40.0, "keep": 10.0}
        }}));
    }
    json!({"format": "marionette.scene", "version": 1, "resources": resources, "entities": entities})
        .to_string()
}

fn sim(text: &str) -> Sim {
    Sim::with_modules(text, None, 1, modules(), std::env::temp_dir()).unwrap()
}

fn entity(sim: &mut Sim, id: u64) -> Entity {
    let mut q = sim.world.query::<(Entity, &SceneId)>();
    q.iter(&sim.world).find(|(_, i)| i.0 == id).unwrap().0
}

fn stroke(mode: GroundEditMode, x: f64, z: f64, radius: f64, amount: i64) -> GroundEdit {
    GroundEdit {
        mode,
        x,
        z,
        radius,
        amount,
        layer: 1,
        height: 0,
    }
}

fn component(s: &mut Sim) -> TerrainTiles {
    let e = entity(s, 1);
    s.world.get::<TerrainTiles>(e).unwrap().clone()
}

/// Height in mm at a world point through the ground seam.
fn seam_mm(s: &Sim, x_mm: i64, z_mm: i64) -> i64 {
    let access = *s.world.resource::<GroundAccess>();
    let read = GroundRead {
        x_mm: x_mm - 1,
        z_mm: z_mm - 1,
        cell_mm: 2,
        columns: 1,
        rows: 1,
    };
    let mut out = [0i64];
    (access.heights)(&s.world, &read, &mut out);
    out[0]
}

#[test]
fn a_small_world_loads_every_tile_and_bodies_rest_across_borders() {
    let spots = [
        [10.0, 9.0, 10.0],
        [64.0, 9.0, 64.3],
        [100.0, 9.0, 30.0],
        [127.5, 9.0, 127.5],
    ];
    let mut s = sim(&scene(tiled(2, false, [0.0, 1.0, 0.0]), &spots, None));
    s.run(240);
    let info = tiles::info(&s.world, 1).unwrap();
    assert_eq!((info.loaded, info.bodies, info.edited_tiles), (4, 4, 0));
    assert_eq!(info.tile_m, 64.0);
    let access = *s.world.resource::<GroundAccess>();
    for (i, p) in spots.iter().enumerate() {
        let e = entity(&mut s, 2 + i as u64);
        let t = *s.world.get::<Transform>(e).unwrap();
        let (h, n) =
            (access.height_at)(&s.world, f64::from(t.translation.x), f64::from(t.translation.z)).unwrap();
        let gap = (f64::from(t.translation.y) - h) * n[1] - 0.25;
        assert!(
            gap.abs() < 0.01,
            "ball {i} from {p:?} rests {gap} m off the ground"
        );
    }
    // A small world's tiles never change: no loaded list is written.
    assert!(component(&mut s).loaded.is_empty());
    // Drawing: every chunk of every tile once its meshes are built (4 tiles x 1 chunk).
    let hooks = s.world.resource::<BulkDrawHooks>().clone();
    let mut out = Vec::new();
    let ctx = BulkDrawContext {
        alpha: 1.0,
        eye: Some([10.0, 20.0, 10.0]),
        forward: Some([1.0, 0.0, 0.0]),
    };
    for h in &hooks.0 {
        h(&s.world, &ctx, &mut out);
    }
    assert_eq!(out.len(), 4);
    assert_eq!(tiles::info(&s.world, 1).unwrap().waiting_meshes, 0);
}

#[test]
fn a_stroke_across_a_tile_corner_writes_every_tile_and_they_still_meet() {
    let text = scene(tiled(2, false, [0.0, 0.0, 0.0]), &[], None);
    let run = || {
        let mut s = sim(&text);
        s.run(2);
        let g = entity(&mut s, 1);
        let n = tiles::edit(
            &mut s.world,
            g,
            &stroke(GroundEditMode::Raise, 64.0, 64.0, 6.0, 400),
        )
        .unwrap();
        assert!(n > 80, "{n}");
        tiles::edit(
            &mut s.world,
            g,
            &stroke(GroundEditMode::Smooth, 63.0, 65.5, 4.0, 60),
        )
        .unwrap();
        tiles::edit(
            &mut s.world,
            g,
            &stroke(GroundEditMode::Paint, 64.0, 60.0, 5.0, 200),
        )
        .unwrap();
        s.run(3);
        s
    };
    let (mut a, mut b) = (run(), run());
    let edited = component(&mut a).edited;
    assert_eq!(edited.len(), 4, "the stroke reaches all four tiles");
    assert_eq!(edited, component(&mut b).edited);
    assert_eq!(a.state_hash(), b.state_hash());
    for k in [(0, 0), (1, 0), (0, 1), (1, 1)] {
        assert_eq!(
            tiles::tile_bytes(&a.world, 1, k.0, k.1),
            tiles::tile_bytes(&b.world, 1, k.0, k.1)
        );
    }
    // Shared border vertices are equal in both tiles: read each tile's own copy at the
    // border by asking a point just inside each side.
    for z in [58_000i64, 62_000, 64_000, 66_000, 70_000] {
        let left = seam_mm(&a, 63_999, z);
        let right = seam_mm(&a, 64_001, z);
        assert!(
            (left - right).abs() <= 5,
            "tiles part at z {z}: {left} vs {right}"
        );
    }
    let centre = seam_mm(&a, 64_000, 64_000);
    assert!(centre > seam_mm(&a, 20_000, 20_000) - 10_000 && centre != NO_GROUND);
    // A seam read spanning all four tiles is on ground everywhere.
    let access = *a.world.resource::<GroundAccess>();
    let read = GroundRead {
        x_mm: 56_000,
        z_mm: 56_000,
        cell_mm: 500,
        columns: 32,
        rows: 32,
    };
    let mut out = vec![0i64; read.len()];
    assert_eq!((access.heights)(&a.world, &read, &mut out), 32 * 32);
    // Edits are scene text: a world loaded from it has the same ground.
    let mut c = sim(&a.snapshot().to_text());
    c.run(1);
    for k in [(0, 0), (1, 1)] {
        assert_eq!(
            tiles::tile_bytes(&a.world, 1, k.0, k.1),
            tiles::tile_bytes(&c.world, 1, k.0, k.1)
        );
    }
    // A restored snapshot goes on exactly like the run it came from.
    let snap = a.save_state();
    let mut d = sim(&text);
    d.restore(&snap).unwrap();
    a.run(30);
    d.run(30);
    assert_eq!(a.state_hash(), d.state_hash());
    // Lowering by the same amount puts the raised tiles back to their source.
    let g = entity(&mut b, 1);
    let mut e = stroke(GroundEditMode::Raise, 30.0, 30.0, 3.0, 50);
    tiles::edit(&mut b.world, g, &e).unwrap();
    let with = component(&mut b).edited.len();
    e.mode = GroundEditMode::Lower;
    tiles::edit(&mut b.world, g, &e).unwrap();
    assert_eq!(component(&mut b).edited.len(), with);
}

#[test]
fn tiles_follow_world_cells_and_strokes_on_unloaded_tiles_are_refused() {
    // 8 x 8 tiles of 64 m; cells of 64 m; the walker starts in tile (1, 1) and walks +X at
    // 30 m/s.
    let text = scene(
        tiled(8, true, [0.0, 0.0, 0.0]),
        &[],
        Some(([96.0, 96.0], [30.0, 0.0])),
    );
    let mut s = sim(&text);
    // Nothing loads before the first tick; cells are chosen at the end of a tick, and their
    // tiles load in the next one, before physics.
    assert_eq!(tiles::info(&s.world, 1).map_or(0, |i| i.loaded), 0);
    s.run(2);
    let first = tiles::info(&s.world, 1).unwrap();
    assert!(first.loaded >= 2 && first.loaded <= 9, "{first:?}");
    s.run(5);
    let loaded: Vec<(u32, u32)> = component(&mut s).loaded.iter().map(|k| (k.x, k.z)).collect();
    assert!(loaded.contains(&(1, 1)), "{loaded:?}");
    assert!(!loaded.contains(&(5, 1)));
    // A stroke on a tile far away is refused with the code and changes nothing.
    let g = entity(&mut s, 1);
    let before = s.state_hash();
    let err = tiles::edit(
        &mut s.world,
        g,
        &stroke(GroundEditMode::Raise, 400.0, 96.0, 3.0, 100),
    )
    .unwrap_err();
    assert!(err.starts_with(engine_terrain::codes::TILE_UNLOADED), "{err}");
    assert_eq!(before, s.state_hash());
    // Dig in tile (1, 1), keep its bytes, walk away until it unloads, walk back.
    tiles::edit(
        &mut s.world,
        g,
        &stroke(GroundEditMode::Lower, 96.0, 96.0, 5.0, 300),
    )
    .unwrap();
    s.run(1);
    let dug = tiles::tile_bytes(&s.world, 1, 1, 1).unwrap();
    assert_eq!(component(&mut s).edited.len(), 1);
    s.run(600); // 300 m east
    assert!(
        tiles::tile_bytes(&s.world, 1, 1, 1).is_none(),
        "tile (1, 1) unloaded"
    );
    assert!(
        tiles::tile_bytes(&s.world, 1, 5, 1).is_some(),
        "tile (5, 1) loaded"
    );
    assert_eq!(
        component(&mut s).edited.len(),
        1,
        "the edits stay in the component"
    );
    // Loads and unloads are events.
    let log = s.world.resource::<EventLog>();
    let names: Vec<&str> = log.events.iter().map(|e| e.kind.as_str()).collect();
    assert!(names.contains(&"terrain_tile_loaded") && names.contains(&"terrain_tile_unloaded"));
    // Back west.
    let w = entity(&mut s, 100);
    s.world.get_mut::<engine_core::builtin::Velocity>(w).unwrap().x = -30.0;
    s.run(600);
    assert_eq!(
        tiles::tile_bytes(&s.world, 1, 1, 1).unwrap(),
        dug,
        "edit, unload, load: same bytes"
    );
}

#[test]
fn a_restore_loads_the_tiles_it_had_and_goes_on_the_same() {
    let text = scene(
        tiled(8, true, [0.0, 0.0, 0.0]),
        &[[96.0, 9.0, 96.0]],
        Some(([96.0, 96.0], [20.0, 5.0])),
    );
    let mut a = sim(&text);
    a.run(30);
    let g = entity(&mut a, 1);
    tiles::edit(
        &mut a.world,
        g,
        &stroke(GroundEditMode::Raise, 110.0, 100.0, 6.0, 200),
    )
    .unwrap();
    a.run(60);
    let snap = a.save_state();
    let mut b = sim(&text);
    b.restore(&snap).unwrap();
    assert_eq!(
        tiles::info(&a.world, 1).unwrap().loaded,
        tiles::info(&b.world, 1).unwrap().loaded
    );
    a.run(300);
    b.run(300);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn edited_tiles_are_save_parts_that_join_back() {
    let text = scene(tiled(2, false, [0.0, 0.0, 0.0]), &[], None);
    let mut s = sim(&text);
    s.run(1);
    let g = entity(&mut s, 1);
    tiles::edit(
        &mut s.world,
        g,
        &stroke(GroundEditMode::Raise, 10.0, 10.0, 4.0, 100),
    )
    .unwrap();
    tiles::edit(
        &mut s.world,
        g,
        &stroke(GroundEditMode::Raise, 100.0, 100.0, 4.0, 100),
    )
    .unwrap();
    let whole = s.snapshot();
    let mut cut: Scene = whole.clone();
    let mut parts = Vec::new();
    (tiles::PARTS.split)(&mut cut, &mut parts);
    let keys: Vec<&str> = parts.iter().map(|p| p.key.as_str()).collect();
    assert_eq!(keys, ["1_0_0", "1_1_1"]);
    assert!(parts.iter().all(|p| engine_core::parts::valid_name(&p.key, 64)));
    assert_ne!(cut.to_text(), whole.to_text());
    let migrate = engine_core::parts::PartMigrate {
        current: 1,
        run: &|_, _| Ok(()),
    };
    (tiles::PARTS.join)(&mut cut, parts, &migrate).unwrap();
    assert_eq!(cut.to_text(), whole.to_text());
    // A part without its tile is refused.
    let stray = engine_core::parts::Part {
        key: "1_7_7".into(),
        version: 1,
        bytes: b"0:AA".to_vec(),
    };
    assert!((tiles::PARTS.join)(&mut cut, vec![stray], &migrate).is_err());
}

#[test]
fn tile_files_are_read_and_bad_fields_are_refused() {
    let dir = engine_host::temp_dir("terrain-tiles").unwrap();
    let folder = dir.path().join("tiles");
    std::fs::create_dir_all(&folder).unwrap();
    let side = 65;
    let heights: Vec<u16> = (0..side * side).map(|i| (i % side) as u16 * 10).collect();
    let weights = vec![[0, 255, 0, 0]; side * side];
    std::fs::write(
        tiles::tile_path(&folder, 1, 0),
        tiles::encode_tile(side, &heights, &weights),
    )
    .unwrap();
    let mut ground = tiled(2, false, [0.0, 0.0, 0.0]);
    ground["TerrainTiles"]["folder"] = json!("tiles");
    let text = scene(ground, &[], None);
    let mut s = Sim::with_modules(&text, None, 1, modules(), dir.path().to_path_buf()).unwrap();
    s.run(1);
    let bytes = tiles::tile_bytes(&s.world, 1, 1, 0).unwrap();
    assert_eq!(bytes, tiles::encode_tile(side, &heights, &weights));
    // Vertex 10 along X of tile (1, 0) is 100 steps of 5 mm.
    assert_eq!(seam_mm(&s, 74_000, 0), 500);
    // A tile side that is not a multiple of 8 m is refused.
    let mut bad = tiled(2, false, [0.0, 0.0, 0.0]);
    bad["TerrainTiles"]["cell_mm"] = json!(900);
    assert!(Sim::with_modules(&scene(bad, &[], None), None, 1, modules(), std::env::temp_dir()).is_err());
    let mut many = tiled(9, false, [0.0, 0.0, 0.0]);
    many["TerrainTiles"]["tiles_x"] = json!(9);
    assert!(Sim::with_modules(&scene(many, &[], None), None, 1, modules(), std::env::temp_dir()).is_err());
}

/// Damaged tile files are named in (x, z) order whichever thread read them, and a name with no
/// file behind it (missing, or a folder) is made from the noise (decision 0961).
#[test]
fn damaged_tiles_are_named_in_order_and_missing_ones_are_noise() {
    let dir = engine_host::temp_dir("terrain-bad-tiles").unwrap();
    let folder = dir.path().join("tiles");
    std::fs::create_dir_all(tiles::tile_path(&folder, 2, 0)).unwrap();
    let mut ground = tiled(3, false, [0.0, 0.0, 0.0]);
    ground["TerrainTiles"]["folder"] = json!("tiles");
    let text = scene(ground, &[], None);
    let load = || Sim::with_modules(&text, None, 1, modules(), dir.path().to_path_buf());
    let mut s = load().unwrap();
    s.step();
    let noise = sim(&scene(tiled(3, false, [0.0, 0.0, 0.0]), &[], None));
    for (x, z) in [(0, 0), (2, 0), (2, 2)] {
        assert_eq!(
            tiles::tile_bytes(&s.world, 1, x, z),
            tiles::tile_bytes(&noise.world, 1, x, z),
            "{x} {z}"
        );
    }
    let whole = tiles::encode_tile(65, &[0; 65 * 65], &vec![[255, 0, 0, 0]; 65 * 65]);
    std::fs::write(tiles::tile_path(&folder, 1, 0), b"something else").unwrap();
    std::fs::write(tiles::tile_path(&folder, 0, 1), &whole[..5000]).unwrap();
    std::fs::write(tiles::tile_path(&folder, 2, 1), b"").unwrap();
    let err = match load() {
        Ok(_) => panic!("damaged tiles must be refused"),
        Err(e) => e.to_string(),
    };
    let at: Vec<usize> = [
        "0_1.tile: 5000 bytes",
        "1_0.tile: not a tile",
        "2_1.tile: not a tile",
    ]
    .iter()
    .map(|t| err.find(t).unwrap_or_else(|| panic!("{t} not in {err}")))
    .collect();
    assert!(at.is_sorted(), "{err}");
}

/// Heights just before a tile border: a point less than half a millimetre from it belongs, in
/// whole millimetres, to the next tile, and must read that tile's near edge, not its far side.
#[test]
fn heights_hold_right_up_to_a_tile_border() {
    let mut s = sim(&scene(tiled(3, false, [0.0, 0.0, 0.0]), &[], None));
    s.step();
    let height = |x: f64, z: f64| {
        let ground = s.world.resource::<GroundAccess>();
        (ground.height_at)(&s.world, x, z).unwrap().0
    };
    for border in [64.0, 128.0] {
        for other in [10.3, 50.0, 100.7] {
            for off in [0.0001, 0.0004, 0.0006] {
                for (at, near) in [
                    (height(border, other), height(border - off, other)),
                    (height(other, border), height(other, border - off)),
                    (height(border, other), height(border + off, other)),
                ] {
                    assert!((at - near).abs() < 0.01, "{border} {other} {off}: {at} {near}");
                }
            }
        }
    }
}
