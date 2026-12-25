//! A game's own code plants, finds, restages and takes scattered copies through `engine_sdk`
//! names alone (decision 0855).
#![cfg(all(feature = "scatter", feature = "terrain"))]

use engine_sdk::{Engine, ScatterAccess, ScatterFilter, ScatterPlant};

const SCENE: &str = r#"{"format": "marionette.scene", "version": 1,
  "resources": {"FixedStep": {"dt": 0.016666668}},
  "entities": [
    {"id": 1, "components": {
      "Terrain": {"heights": "", "noise": {"kind": 1, "seed": 4, "wavelength_m": 40.0,
          "amplitude_m": 0.0, "octaves": 1},
        "columns": 16, "rows": 16, "cell_mm": 1000, "step_mm": 5,
        "layers": [{"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0},
          "roughness": 0.9, "tiling_m": 4.0, "numbers": []}],
        "splat": "", "edits": []},
      "Transform": {"translation": {"x": -8.0, "y": 0.0, "z": -8.0},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}}}},
    {"id": 2, "components": {
      "Scatter": {"items": [{"asset": "primitive:cone", "weight": 1.0, "height_m": 2.0,
          "sway": 0.0, "collider_radius": 0.0, "color": {"r": 0.1, "g": 0.4, "b": 0.1, "a": 1.0}}],
        "surface": "Ground", "size_x": 12.0, "size_z": 12.0, "density": 1.0, "spacing": 0.0,
        "min_height": 50.0, "max_height": 100.0, "max_slope_degrees": 60.0, "mask_m": 0.0,
        "mask_cut": 0.0, "turn_degrees": 0.0, "scale_min": 1.0, "scale_max": 1.0, "seed": 1,
        "reach": 20.0, "cell_m": 4.0, "far_m": 0.0, "thin_m": 0.0},
      "ScatterState": {"stages": [{"item": 0, "stage": 1, "asset": "primitive:capsule",
          "scale": 1.0, "height_m": 0.0, "collider": false, "prefab": ""}],
        "rules": [], "period": 0, "cells": [], "next_id": 0},
      "Transform": {"translation": {"x": 0.0, "y": 0.0, "z": 0.0},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}}}}
  ]}"#;

#[test]
fn a_copy_is_planted_found_restaged_and_taken() -> Result<(), Box<dyn std::error::Error>> {
    let mut sim = Engine::standard().load_text(SCENE, None, 1, std::path::Path::new("."))?;
    sim.run(1);
    let plants = *sim.world.get_resource::<ScatterAccess>().ok_or("no scatter")?;
    let row = (plants.plant)(
        &mut sim.world,
        2,
        ScatterPlant {
            item: 0,
            stage: 0,
            at: [1.0, 5.0, 2.0],
            turn_degrees: 0.0,
            scale: 1.0,
        },
    )?;
    let near = (plants.near)(&sim.world, 2, [1.0, 0.0, 2.0], 0.5, 8, 0);
    assert_eq!(near.len(), 1);
    assert_eq!(near[0].row, row);
    assert!(
        near[0].position[1].abs() < 0.01,
        "it stands on the ground: {near:?}"
    );
    let all = ScatterFilter::default();
    assert_eq!((plants.set_stage)(&mut sim.world, 2, all, 1, 8)?, 1);
    (plants.set_data)(&mut sim.world, 2, row, [7, 9])?;
    let seen = (plants.row)(&sim.world, 2, row).ok_or("gone")?;
    assert_eq!((seen.stage, seen.data), (1, [7, 9]));
    let taken = (plants.take)(&mut sim.world, None, 2, row)?;
    assert!(taken > 0);
    assert_eq!((plants.count)(&sim.world, 2, all)?, 0);
    Ok(())
}
