//! Water on cells as coarse as a tile's coarse samples (decision 0997): a dig moves the ground a
//! whole coarse step past the vertices it changed, because coarse heights are blended between
//! their points. The water used to read only the cells under the changed rectangle again, so a
//! run went on with old ground beside the dig and a run restored from its snapshot did not.
//! Navigation reads one cell further than the rectangle already, which is enough: checked too.

use engine_core::Sim;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_fluid::FluidModule),
        Box::new(engine_nav::NavModule),
    ])
}

/// One tile of 64 cells of 1 m (coarse samples 4 m apart) under a field of 4 m cells, 1 m deep.
fn sim() -> Sim {
    let at: Value = json!({
        "translation": {"x": 0.0, "y": 0.0, "z": 0.0},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    });
    let text = json!({"format": "marionette.scene", "version": 1,
    "resources": {
        "FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}}
    },
    "entities": [
        {"id": 1, "name": "ground", "components": {
            "TerrainTiles": {
                "folder": "", "tiles_x": 1, "tiles_z": 1, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
                "noise": {"kind": 1, "seed": 3, "wavelength_m": 40.0, "amplitude_m": 0.0, "octaves": 1},
                "layers": [], "follow_cells": false, "loaded": [], "edited": []
            },
            "Transform": at}},
        {"id": 2, "name": "water", "components": {
            "FluidField": {"types": "", "cells": {"x": 16, "z": 16}, "cell_mm": 4000, "layers": 1,
                "ground": {"Ground": {"detail": 2}}, "edges": "Closed", "every": 1, "chunks": []},
            "Transform": at}},
        // Paths on coarse cells too, whose middles lie nearly a metre past the samples: there a
        // change reaches furthest. Any slope at all closes a cell.
        {"id": 3, "name": "paths", "components": {
            "NavArea": {"size": {"x": 48.0, "y": 80.0, "z": 48.0}, "cell": 4.0, "clearance": 0.0,
                "max_grade": 0.001, "step_height": 9.0},
            "NavGround": {"cells_per_tick": 0, "cost_number": -1},
            "Transform": {"translation": {"x": 32.9, "y": 0.0, "z": 32.9}, "rotation": at["rotation"],
                "scale": at["scale"]}}}
    ]})
    .to_string();
    let mut s = Sim::with_modules(
        &text,
        Some("t.scene.json"),
        1,
        modules(),
        Path::new(".").to_path_buf(),
    )
    .unwrap();
    engine_fluid::fill_level(&mut s.world, None, "water", engine_fluid::Region::All, 1.0).unwrap();
    s
}

/// The ground the water stands on, cell by cell.
fn beds(s: &Sim) -> Vec<f32> {
    (0..256)
        .map(|c| {
            let (x, z) = ((c % 16) as f32 * 4.0 + 2.0, (c / 16) as f32 * 4.0 + 2.0);
            engine_fluid::sample(&s.world, None, x, z).unwrap().ground
        })
        .collect()
}

/// Every path cell's height and whether it may be walked.
fn walks(s: &Sim) -> Vec<(f32, bool)> {
    let nav = s.world.resource::<engine_nav::NavWorld>();
    let g = nav.grid(3).unwrap();
    (0..g.height.len())
        .map(|c| (g.height[c], g.base[c] > 0))
        .collect()
}

#[test]
fn coarse_water_and_paths_follow_a_dig_past_its_edge() {
    // Strokes whose edges fall at different places of a 4 m cell; the second ends on a sample.
    for (k, (at, radius)) in [(32.0, 5.0), (31.0, 5.5), (33.5, 6.0), (35.0, 6.5)]
        .into_iter()
        .enumerate()
    {
        let mut a = sim();
        a.step();
        let e = GroundEdit {
            mode: GroundEditMode::Raise,
            x: at,
            z: at,
            radius,
            amount: 2000,
            layer: 0,
            height: 0,
        };
        assert!(GroundAccess::edit(&mut a.world, &e).unwrap().unwrap() > 0);
        a.step();
        let mut b = sim();
        b.restore(&a.save_state()).unwrap();
        assert_eq!(beds(&a), beds(&b), "stroke {k}");
        b.step();
        a.step();
        assert_eq!(walks(&a), walks(&b), "stroke {k}");
        for _ in 0..30 {
            a.step();
            b.step();
        }
        assert_eq!(a.state_hash(), b.state_hash(), "stroke {k}");
        assert!(engine_fluid::summary(&a.world, None).unwrap().conserved);
    }
}
