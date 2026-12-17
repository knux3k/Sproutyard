//! Ground everywhere (package WLD-19, decision 0652): over a tile that is not loaded, a seam
//! read of cells as coarse as the tile's coarse step answers from coarse heights made from
//! its file, its noise and its edits, never from a mesh or a body. A coarse read gives the
//! same numbers whether the tile is loaded or not, equal to the loaded tile's heights at the
//! sample centres, on flat and round ground; a finer read over a tile not loaded finds none; a world-wide sea with one anchor holds water on every
//! face; hashes are the same on 1 and 4 threads and after a snapshot (the cache starts empty
//! there).

use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode, GroundRead, NO_GROUND};
use engine_core::round::{FACES, Sphere};
use engine_terrain::tiles::{self, COARSE};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// A face of two 64 m tiles: the radius whose quarter circle is 128 m.
const RADIUS: f64 = 81.487_330_863_050_4;
const SIDE: f64 = 128.0;
const STEP_MM: i64 = 5;
/// A tile is 64 cells of 1 m: its coarse step is 4 m.
const TILE_MM: i64 = 64_000;
const COARSE_MM: i64 = TILE_MM / COARSE as i64;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_cells::CellsModule),
        Box::new(engine_fluid::FluidModule),
    ])
}

fn at(t: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

/// Tiled ground: `nx` by `nz` tiles of 64 cells of 1 m, noise up to 12 m. `follow` without
/// world cells loads nothing; without it every tile is loaded.
fn tiled(nx: u32, nz: u32, follow: bool, folder: &str, edited: Value) -> Value {
    json!({
        "folder": folder,
        "tiles_x": nx, "tiles_z": nz, "tile_cells": 64, "cell_mm": 1000, "step_mm": STEP_MM,
        "noise": {"kind": 1, "seed": 7, "wavelength_m": 30.0, "amplitude_m": 12.0, "octaves": 3},
        "layers": [],
        "follow_cells": follow,
        "loaded": [],
        "edited": edited
    })
}

fn scene(components: Value, extra: Vec<Value>, cells: bool) -> String {
    let mut entities = vec![json!({"id": 1, "name": "ground", "components": components})];
    entities.extend(extra);
    let mut resources = json!({
        "FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}}
    });
    if cells {
        resources["WorldCells"] =
            json!({"folder": "cells", "cell_m": 32.0, "bands": [100.0], "lead": 2, "per_tick": 50});
    }
    json!({"format": "marionette.scene", "version": 1, "resources": resources, "entities": entities})
        .to_string()
}

fn sim(text: &str, dir: &Path, threads: usize) -> Sim {
    let mut s = Sim::with_modules(text, None, 1, modules(), dir.to_path_buf()).unwrap();
    s.world.insert_resource(engine_jobs::Jobs::with_threads(threads));
    s
}

/// The seam's answer over `columns` x `rows` cells of `cell_mm` from (`x_mm`, `z_mm`).
fn read(s: &Sim, x_mm: i64, z_mm: i64, cell_mm: i64, columns: usize, rows: usize) -> Vec<i64> {
    let access = *s.world.resource::<GroundAccess>();
    let r = GroundRead {
        x_mm,
        z_mm,
        cell_mm,
        columns,
        rows,
    };
    let mut out = vec![0i64; r.len()];
    (access.heights)(&s.world, &r, &mut out);
    out
}

fn loaded(s: &mut Sim) -> usize {
    tiles::info(&s.world, 1).map_or(0, |i| i.loaded)
}

/// Every coarse sample of the area: a coarse read of loaded tiles (`a`) and of tiles not
/// loaded (`b`) give the same numbers, so streaming never changes a coarse reader's ground,
/// and they equal the loaded tile's own height at each sample's centre.
fn assert_coarse_matches(a: &Sim, b: &Sim, x_mm: i64, z_mm: i64, n: usize) {
    let (la, lb) = (
        read(a, x_mm, z_mm, COARSE_MM, n, n),
        read(b, x_mm, z_mm, COARSE_MM, n, n),
    );
    for (k, (p, q)) in la.iter().zip(&lb).enumerate() {
        assert_ne!(*p, NO_GROUND, "loaded ground at sample {k}");
        assert_eq!(
            p, q,
            "coarse read of a loaded tile and of one not loaded, sample {k}"
        );
        // A read of 1 mm cells is a point read of the loaded tile.
        let (i, j) = ((k % n) as i64, (k / n) as i64);
        let point = read(
            a,
            x_mm + i * COARSE_MM + COARSE_MM / 2,
            z_mm + j * COARSE_MM + COARSE_MM / 2,
            1,
            1,
            1,
        );
        assert_eq!(point[0], *p, "coarse sample {k} against the loaded height there");
    }
}

#[test]
fn coarse_ground_equals_loaded_ground_at_the_coarse_step_on_flat_tiles() {
    let dir = engine_host::temp_dir("coarse-flat").unwrap();
    // Tile (1, 1) has a file: a ramp of 2 steps a vertex along X.
    let side = 65;
    let ramp: Vec<u16> = (0..side * side).map(|k| (k % side) as u16 * 2).collect();
    let folder = dir.path().join("tiles");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        tiles::tile_path(&folder, 1, 1),
        tiles::encode_tile(side, &ramp, &vec![[255, 0, 0, 0]; side * side]),
    )
    .unwrap();
    let ground = |follow: bool, edited: Value| json!({"TerrainTiles": tiled(3, 3, follow, "tiles", edited), "Transform": at([0.0; 3])});
    let mut a = sim(&scene(ground(false, json!([])), vec![], false), dir.path(), 1);
    a.step();
    assert_eq!(loaded(&mut a), 9);
    // A stroke on tile (2, 0) while loaded: its edits then travel in the component.
    let access = *a.world.resource::<GroundAccess>();
    (access.edit)(
        &mut a.world,
        &GroundEdit {
            mode: GroundEditMode::Raise,
            x: 160.0,
            z: 30.0,
            radius: 12.0,
            amount: 800,
            layer: 0,
            height: 0,
        },
    )
    .unwrap();
    a.step();
    let edited = {
        let mut q = a.world.query::<&tiles::TerrainTiles>();
        serde_json::to_value(
            q.iter(&a.world)
                .flat_map(|t| t.edited.iter())
                .map(|e| json!({"x": e.x, "z": e.z, "blocks": e.blocks}))
                .collect::<Vec<_>>(),
        )
        .unwrap()
    };
    assert_ne!(edited, json!([]));
    let mut b = sim(&scene(ground(true, edited), vec![], false), dir.path(), 1);
    b.step();
    assert_eq!(loaded(&mut b), 0, "no world cells: nothing loads");
    let n = 3 * COARSE;
    assert_coarse_matches(&a, &b, 0, 0, n);
    // Finer cells over a tile not loaded still find no ground.
    assert!(
        read(&b, 10_000, 10_000, 1_000, 4, 4)
            .iter()
            .all(|h| *h == NO_GROUND)
    );
    // Coarser cells off the sample centres are answered too.
    assert!(
        read(&b, 1_000, 3_000, 2 * COARSE_MM, 12, 12)
            .iter()
            .all(|h| *h != NO_GROUND)
    );
}

#[test]
fn coarse_ground_equals_loaded_ground_on_every_face_of_a_round_world() {
    let dir = engine_host::temp_dir("coarse-round").unwrap();
    let planet = |follow: bool| {
        json!({
            "RoundWorld": {"radius_m": RADIUS, "face_cells": 4},
            "TerrainTiles": tiled(12, 2, follow, "", json!([])),
            "Transform": at([0.0; 3])
        })
    };
    let mut a = sim(&scene(planet(false), vec![], false), dir.path(), 1);
    let mut b = sim(&scene(planet(true), vec![], false), dir.path(), 1);
    a.step();
    b.step();
    assert_eq!(loaded(&mut a), 24);
    assert_eq!(loaded(&mut b), 0);
    // A read crossing a face edge is refused, so each face is read by itself.
    for f in 0..FACES as i64 {
        assert_coarse_matches(&a, &b, f * 2 * TILE_MM, 0, 2 * COARSE);
    }
}

/// A round world of noise tiles following world cells round one anchor on face 2, and a
/// coarse field of 8 m cells over its six faces, ground from the terrain.
fn sea_scene() -> String {
    let p = Sphere::new(RADIUS, SIDE).point_at(2, 64.0, 64.0, 20.0);
    let planet = json!({
        "RoundWorld": {"radius_m": RADIUS, "face_cells": 4},
        "TerrainTiles": tiled(12, 2, true, "", json!([])),
        "FluidField": {"types": "", "cells": {"x": 96, "z": 16}, "cell_mm": 8000, "layers": 1,
            "ground": {"Ground": {"detail": 1}}, "edges": "Closed", "every": 2, "chunks": []},
        "Transform": at([0.0; 3])
    });
    let anchor = json!({"id": 100, "name": "anchor", "components": {
        "Position": {"x": p[0], "y": p[1], "z": p[2]},
        "StreamAnchor": {"radius": 20.0, "keep": 8.0}
    }});
    scene(planet, vec![anchor], true)
}

/// Fluid on each face (cm3), read by face rectangles of the strip.
fn per_face(s: &Sim) -> Vec<u64> {
    (0..FACES)
        .map(|f| {
            let x0 = f as f32 * SIDE as f32;
            let region = engine_fluid::Region::Rect {
                x0,
                z0: 0.0,
                x1: x0 + SIDE as f32,
                z1: SIDE as f32,
            };
            engine_fluid::volume(&s.world, None, region, None)
                .unwrap()
                .iter()
                .map(|v| v.1)
                .sum()
        })
        .collect()
}

#[test]
fn a_world_wide_sea_with_one_anchor_holds_water_on_every_face() {
    let dir = engine_host::temp_dir("coarse-sea").unwrap();
    let mut s = sim(&sea_scene(), dir.path(), 4);
    s.run(10);
    let near = loaded(&mut s);
    assert!(
        near > 0 && near < 12,
        "only the tiles round the anchor load: {near}"
    );
    // A sea 8 m above the sphere, where the noise ground (0 to 12 m) is lower.
    engine_fluid::fill_level(&mut s.world, None, "water", engine_fluid::Region::All, 8.0).unwrap();
    s.run(300);
    let faces = per_face(&s);
    assert!(
        faces.iter().all(|v| *v > 1_000_000),
        "water on every face: {faces:?} cm3"
    );
    let sum = engine_fluid::summary(&s.world, None).unwrap();
    assert!(sum.conserved);
}

#[test]
fn coarse_ground_hashes_alike_on_any_thread_count_and_after_a_snapshot() {
    let dir = engine_host::temp_dir("coarse-hash").unwrap();
    let (mut a, mut b) = (sim(&sea_scene(), dir.path(), 1), sim(&sea_scene(), dir.path(), 4));
    for s in [&mut a, &mut b] {
        s.run(5);
        engine_fluid::fill_level(&mut s.world, None, "water", engine_fluid::Region::All, 8.0).unwrap();
    }
    for _ in 0..120 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    // A restored world starts with no coarse heights kept: they are made again, the same.
    let text = a.snapshot().to_text();
    let mut c = sim(&text, dir.path(), 2);
    for _ in 0..120 {
        a.step();
        c.step();
    }
    assert_eq!(a.snapshot().to_text(), c.snapshot().to_text());
}
