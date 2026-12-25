//! A coarse fluid field reading streamed ground finely (decision 0869): a field of cells at
//! least a tile's coarse step wide, read at several samples a cell, gets its samples from the
//! tiles' coarse heights blended between their points, loaded or not. Two worlds with
//! different tiles loaded hold the same water bytes; the samples really are finer than the
//! coarse step (the fill differs from one sample a cell); tiles loading and unloading round a
//! moving anchor leave the water and its total as in a world that loads nothing; a dig over
//! a loaded tile and over one not loaded changes the water alike.

use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode};
use engine_terrain::tiles;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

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

/// 4 x 4 tiles of 64 cells of 1 m (coarse step 4 m), noise up to 6 m; a field of 8 m cells
/// over all 256 m read at `detail` samples a side. `follow` without world cells (`cells`
/// false) loads nothing; without `follow` every tile is loaded.
fn scene(follow: bool, cells: bool, detail: u32, anchor: Option<[f32; 3]>) -> String {
    let ground = json!({
        "TerrainTiles": {
            "folder": "", "tiles_x": 4, "tiles_z": 4, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 11, "wavelength_m": 40.0, "amplitude_m": 6.0, "octaves": 3},
            "layers": [], "follow_cells": follow, "loaded": [], "edited": []
        },
        "Transform": at([0.0; 3])
    });
    let field = json!({
        "FluidField": {"types": "", "cells": {"x": 32, "z": 32}, "cell_mm": 8000, "layers": 1,
            "ground": {"Ground": {"detail": detail}}, "edges": "Closed", "every": 2, "chunks": []},
        "Transform": at([0.0; 3])
    });
    let mut entities = vec![
        json!({"id": 1, "name": "ground", "components": ground}),
        json!({"id": 2, "name": "water", "components": field}),
    ];
    if let Some(p) = anchor {
        entities.push(json!({"id": 3, "name": "anchor", "components": {
            "Position": {"x": p[0], "y": p[1], "z": p[2]},
            "StreamAnchor": {"radius": 20.0, "keep": 8.0}
        }}));
    }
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

fn sim(text: &str, dir: &Path) -> Sim {
    Sim::with_modules(text, None, 1, modules(), dir.to_path_buf()).unwrap()
}

fn loaded(s: &Sim) -> usize {
    tiles::info(&s.world, 1).map_or(0, |i| i.loaded)
}

/// The water entity's scene text: the field's cells, nothing of the ground.
fn water(s: &mut Sim) -> String {
    let v: Value = serde_json::from_str(&s.snapshot().to_text()).unwrap();
    let e = v["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == 2)
        .unwrap();
    e["components"]["FluidField"].to_string()
}

fn total(s: &Sim) -> u64 {
    engine_fluid::volume(&s.world, None, engine_fluid::Region::All, None)
        .unwrap()
        .iter()
        .map(|v| v.1)
        .sum()
}

/// Fills `s` to 2.5 m, then steps it `ticks`.
fn flood(s: &mut Sim, ticks: u64) {
    s.run(3);
    engine_fluid::fill_level(&mut s.world, None, "water", engine_fluid::Region::All, 2.5).unwrap();
    s.run(ticks);
}

fn dig(s: &mut Sim, x: f64, z: f64) {
    let access = *s.world.resource::<GroundAccess>();
    let e = GroundEdit {
        mode: GroundEditMode::Lower,
        x,
        z,
        radius: 10.0,
        amount: 600,
        layer: 0,
        height: 0,
    };
    (access.edit)(&mut s.world, &e).unwrap();
}

#[test]
fn a_coarse_field_read_finely_holds_the_same_water_with_any_tiles_loaded() {
    let dir = engine_host::temp_dir("coarse-detail").unwrap();
    let mut a = sim(&scene(false, false, 4, None), dir.path());
    let mut b = sim(&scene(true, false, 4, None), dir.path());
    let mut one = sim(&scene(true, false, 1, None), dir.path());
    for s in [&mut a, &mut b, &mut one] {
        flood(s, 200);
    }
    assert_eq!(loaded(&a), 16);
    assert_eq!(loaded(&b), 0);
    assert_eq!(
        water(&mut a),
        water(&mut b),
        "the water depends on what is loaded"
    );
    assert!(total(&a) > 0);
    // Four samples a side fill the uneven cells from their lowest parts: a different sea.
    assert_ne!(total(&a), total(&one), "detail 4 read like detail 1");
    assert_eq!(total(&a), total(&b));
}

#[test]
fn a_dig_changes_the_water_alike_with_different_tiles_loaded_round_it() {
    let dir = engine_host::temp_dir("coarse-detail-dig").unwrap();
    // Every tile loaded, and only the tiles round an anchor at the dig.
    let mut a = sim(&scene(false, false, 4, None), dir.path());
    let mut b = sim(&scene(true, true, 4, Some([100.0, 0.0, 100.0])), dir.path());
    for s in [&mut a, &mut b] {
        flood(s, 50);
    }
    assert!(loaded(&b) > 0 && loaded(&b) < 16, "{} tiles loaded", loaded(&b));
    let before = water(&mut a);
    for s in [&mut a, &mut b] {
        dig(s, 100.0, 100.0);
        s.run(200);
    }
    assert_ne!(water(&mut a), before, "the dig never reached the water");
    assert_eq!(
        water(&mut a),
        water(&mut b),
        "a dig changed the water differently"
    );
    assert_eq!(total(&a), total(&b));
    // Over a tile not loaded a dig is refused and changes nothing.
    let mut c = sim(&scene(true, false, 4, None), dir.path());
    flood(&mut c, 10);
    let access = *c.world.resource::<GroundAccess>();
    let e = GroundEdit {
        mode: GroundEditMode::Lower,
        x: 100.0,
        z: 100.0,
        radius: 10.0,
        amount: 600,
        layer: 0,
        height: 0,
    };
    let left = total(&c);
    assert!((access.edit)(&mut c.world, &e).is_err());
    c.run(20);
    assert_eq!(total(&c), left);
}

#[test]
fn tiles_loading_and_unloading_round_a_moving_anchor_leave_the_water_as_with_none_loaded() {
    let dir = engine_host::temp_dir("coarse-detail-stream").unwrap();
    let mut a = sim(&scene(true, true, 4, Some([30.0, 0.0, 30.0])), dir.path());
    let mut b = sim(&scene(true, false, 4, None), dir.path());
    for s in [&mut a, &mut b] {
        flood(s, 20);
    }
    let start = total(&a);
    assert_eq!(start, total(&b));
    let mut seen = 0;
    for k in 0..400 {
        // The anchor walks across the ground and back: tiles load ahead and unload behind.
        let t = k as f32 / 400.0;
        let x = 30.0 + 200.0 * (1.0 - (2.0 * t - 1.0).abs());
        let mut q = a
            .world
            .query::<(&engine_core::scene::SceneId, &mut engine_core::builtin::Position)>();
        for (id, mut p) in q.iter_mut(&mut a.world) {
            if id.0 == 3 {
                p.x = x;
                p.z = x;
            }
        }
        a.step();
        b.step();
        seen = seen.max(loaded(&a));
    }
    assert!(seen > 0 && seen < 16, "tiles streamed: at most {seen} loaded");
    assert_eq!(water(&mut a), water(&mut b), "streaming moved the water");
    assert_eq!(total(&a), start);
}
