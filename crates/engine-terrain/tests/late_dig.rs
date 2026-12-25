//! Ground changed late in a tick (decision 0897): game code that digs after the fluid step,
//! in the effects stage, used to be lost, since the per-tick list of changes is cleared at
//! the end of the tick. Readers now hold the number of the next change and read it at their
//! next step: the water follows a late dig as it follows one made between ticks, and a
//! snapshot taken while the dig waits continues with the same bytes.

use bevy_ecs::prelude::*;
use engine_core::Sim;
use engine_core::Stage;
use engine_core::ground::{GroundAccess, GroundEdit, GroundEditMode};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;

/// Set before a step: the test module digs in that step's effects stage, once.
#[derive(Resource, Default)]
struct DigNow(bool);

fn dig(world: &mut World) {
    let Some(mut d) = world.get_resource_mut::<DigNow>() else {
        return;
    };
    if !std::mem::take(&mut d.0) {
        return;
    }
    let e = edit();
    let _ = GroundAccess::edit(world, &e);
}

fn edit() -> GroundEdit {
    GroundEdit {
        mode: GroundEditMode::Raise,
        x: 32.0,
        z: 32.0,
        radius: 6.0,
        amount: 400,
        layer: 0,
        height: 0,
    }
}

/// Digs in the effects stage, after the fluid step of the same tick.
struct LateDigger;

impl engine_core::Module for LateDigger {
    fn name(&self) -> &'static str {
        "late_digger"
    }

    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(dig.in_set(Stage::Effects));
    }

    fn init(&self, world: &mut World) -> engine_core::Result<()> {
        world.init_resource::<DigNow>();
        Ok(())
    }
}

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_terrain::TerrainModule),
        Box::new(engine_fluid::FluidModule),
        Box::new(LateDigger),
    ])
}

fn at(t: [f32; 3]) -> Value {
    json!({
        "translation": {"x": t[0], "y": t[1], "z": t[2]},
        "rotation": {"x": 0.0, "y": 0.0, "z": 0.0, "w": 1.0},
        "scale": {"x": 1.0, "y": 1.0, "z": 1.0}
    })
}

/// One tile of 64 cells of 1 m, flat, under a field of 2 m cells reading it, stepped every
/// tick, filled 1 m deep.
fn sim() -> Sim {
    let ground = json!({
        "TerrainTiles": {
            "folder": "", "tiles_x": 1, "tiles_z": 1, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 3, "wavelength_m": 40.0, "amplitude_m": 0.0, "octaves": 1},
            "layers": [], "follow_cells": false, "loaded": [], "edited": []
        },
        "Transform": at([0.0; 3])
    });
    let field = json!({
        "FluidField": {"types": "", "cells": {"x": 32, "z": 32}, "cell_mm": 2000, "layers": 1,
            "ground": {"Ground": {"detail": 1}}, "edges": "Closed", "every": 1, "chunks": []},
        "Transform": at([0.0; 3])
    });
    let text = json!({"format": "marionette.scene", "version": 1,
    "resources": {
        "FixedStep": {"dt": 1.0 / 60.0},
        "PhysicsSettings": {"mode": "Dim3", "gravity": {"x": 0.0, "y": 0.0, "z": 0.0}}
    },
    "entities": [
        {"id": 1, "name": "ground", "components": ground},
        {"id": 2, "name": "water", "components": field}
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

fn ground_under(s: &Sim) -> f32 {
    engine_fluid::sample(&s.world, None, 32.0, 32.0).unwrap().ground
}

#[test]
fn water_follows_a_dig_made_after_its_step_in_the_same_tick() {
    // Dug between ticks: the next step reads it.
    let mut early = sim();
    early.step();
    let flat = ground_under(&early);
    let e = edit();
    GroundAccess::edit(&mut early.world, &e).unwrap().unwrap();
    early.step();
    let dug = ground_under(&early);
    assert!(
        dug > flat + 0.5,
        "the water reads a change made between ticks: {flat} -> {dug}"
    );

    // Dug in the effects stage of the second tick, after the water stepped: read at the third.
    let mut late = sim();
    late.step();
    late.world.insert_resource(DigNow(true));
    late.step();
    late.step();
    assert_eq!(
        ground_under(&late),
        dug,
        "a late dig reaches the water at the next step"
    );
    assert!(engine_fluid::summary(&late.world, None).unwrap().conserved);
}

#[test]
fn a_snapshot_taken_while_a_dig_waits_continues_with_the_same_bytes() {
    let mut a = sim();
    a.step();
    a.world.insert_resource(DigNow(true));
    a.step();
    // The change made in that tick's effects stage waits for the water's next step.
    let snap = a.save_state();
    assert!(
        snap.modules.contains_key("fluid"),
        "the water keeps the change it owes"
    );
    assert!(snap.modules.contains_key("terrain"), "the ground keeps its log");
    let mut b = sim();
    b.restore(&snap).unwrap();
    for _ in 0..30 {
        a.step();
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(ground_under(&a), ground_under(&b));
    assert!(
        ground_under(&b) > ground_under(&sim()) + 0.5,
        "the dig reached the water"
    );
}
