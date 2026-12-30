//! A game's own code moves exact volumes of water and reads it through `engine_sdk` names
//! alone (decision 0853).
#![cfg(feature = "fluid")]

use engine_sdk::{Engine, FluidAccess};

const SCENE: &str = r#"{"format": "marionette.scene", "version": 1,
  "resources": {"FixedStep": {"dt": 0.016666668}},
  "entities": [{"id": 1, "components": {"FluidField": {
    "types": "", "cells": {"x": 8, "z": 8}, "cell_mm": 1000, "layers": 1,
    "ground": {"Flat": {"height": 0.0}}, "edges": "Closed", "every": 1, "chunks": []}}}]}"#;

#[test]
fn a_cell_takes_an_exact_volume_and_the_ledger_counts_it() -> Result<(), Box<dyn std::error::Error>> {
    let engine = Engine::standard();
    let mut sim = engine.load_text(SCENE, None, 1, std::path::Path::new("."))?;
    let water = *sim.world.get_resource::<FluidAccess>().ok_or("no fluid module")?;
    // Radius 0: the one cell under the point.
    let cell = [2.5, 2.5, 0.0];
    assert_eq!((water.add_cm3)(&mut sim.world, "water", cell, 500_001)?, 500_001);
    let [depth, surface] = (water.sample)(&sim.world, 2.5, 2.5).ok_or("off the field")?;
    assert!(
        (depth - 0.500001).abs() < 1e-4 && (surface - depth).abs() < 1e-6,
        "{depth}"
    );
    assert_eq!((water.sample)(&sim.world, 3.5, 2.5).map(|s| s[0]), Some(0.0));
    // Many points at once: the same depths, `None` off the field.
    let mut depths = [None; 3];
    let inside = (water.depths)(&sim.world, &[[2.5, 2.5], [3.5, 2.5], [-1.0, 2.5]], &mut depths);
    assert_eq!((inside, depths), (2, [Some(depth), Some(0.0), None]));
    assert_eq!((water.ledger)(&sim.world, "water"), Some([500_001, 0]));

    sim.run(5);
    let flow = (water.flow)(&sim.world, 3.5, 2.5).ok_or("off the field")?;
    assert!(flow[0] > 0.0, "water runs out along +X: {flow:?}");
    assert_eq!((water.flow)(&sim.world, -1.0, 2.5), None);

    let taken = (water.remove_cm3)(&mut sim.world, "water", [4.0, 4.0, 20.0], 1)?;
    assert_eq!(taken, 1);
    assert_eq!((water.ledger)(&sim.world, ""), Some([500_001, 1]));
    Ok(())
}
