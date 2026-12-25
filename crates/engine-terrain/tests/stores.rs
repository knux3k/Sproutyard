//! Ground stores (package WLD-16, decisions 0579 and 0580): exact moves with both ledgers
//! exact, amounts that survive a tile's unload, one save part per changed tile, spreading
//! that ends the same on one and four threads, and water soaked into the ground and drawn
//! back with the fluid and store ledgers summing to the start.

use bevy_ecs::entity::Entity;
use engine_core::Sim;
use engine_core::ground::{GroundRead, GroundStoreAccess, StoreEdit, StoreEditMode};
use engine_core::module::EventLog;
use engine_core::scene::{Scene, SceneId};
use engine_terrain::stores::{self, GroundStores};
use serde_json::{Value, json};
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

fn store(name: &str, start: u32, spread: u32, cm3: u32, thresholds: &[u32]) -> Value {
    json!({
        "name": name, "unit": "kg", "cell_mm": 8000, "cap": 1000, "spread": spread,
        "cm3_per_unit": cm3, "thresholds": thresholds,
        "start": {"amount": start, "noise": 1, "seed": 4, "wavelength_m": 0.0, "octaves": 1,
                  "low_m": 0.0, "high_m": 0.0, "max_slope_deg": 0.0, "layer": 0, "min_weight": 0}
    })
}

fn stores_of(list: Vec<Value>) -> Value {
    json!({"stores": list, "tiles": [], "ledgers": []})
}

fn layer() -> Value {
    json!({"texture": "", "color": {"r": 0.3, "g": 0.5, "b": 0.2, "a": 1.0}, "roughness": 0.9, "tiling_m": 4.0, "numbers": []})
}

/// A plain terrain of `side` metres (1 m cells, flat).
fn plain(side: u32, stores: Value) -> Value {
    json!({
        "Terrain": {
            "heights": "", "noise": {"kind": 1, "seed": 1, "wavelength_m": 30.0, "amplitude_m": 0.0, "octaves": 1},
            "columns": side, "rows": side, "cell_mm": 1000, "step_mm": 10,
            "layers": [layer()], "splat": "", "edits": []
        },
        "GroundStores": stores,
        "Transform": at([0.0, 0.0, 0.0])
    })
}

/// `n` x `n` tiles of 64 m (gentle noise).
fn tiled(n: u32, follow: bool, stores: Value) -> Value {
    json!({
        "TerrainTiles": {
            "folder": "", "tiles_x": n, "tiles_z": n, "tile_cells": 64, "cell_mm": 1000, "step_mm": 5,
            "noise": {"kind": 1, "seed": 7, "wavelength_m": 40.0, "amplitude_m": 3.0, "octaves": 3},
            "layers": [layer()], "follow_cells": follow, "loaded": [], "edited": []
        },
        "GroundStores": stores,
        "Transform": at([0.0, 0.0, 0.0])
    })
}

fn scene(ground: Value, walker: Option<([f32; 2], [f32; 2])>, extra: Vec<Value>) -> String {
    let mut entities = vec![json!({"id": 1, "name": "ground", "components": ground})];
    entities.extend(extra);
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

fn edit(mode: StoreEditMode, store: &str, to: &str, x: f64, z: f64, radius: f64, amount: u64) -> StoreEdit {
    StoreEdit {
        mode,
        store: store.into(),
        to: to.into(),
        kind: String::new(),
        x,
        z,
        radius,
        amount,
    }
}

fn component(s: &mut Sim) -> GroundStores {
    stores::flush(&mut s.world);
    let e = entity(s, 1);
    s.world.get::<GroundStores>(e).unwrap().clone()
}

/// The amounts of a store over `columns` x `rows` cells of 8 m from world `(x, z)`.
fn amounts(s: &Sim, store: &str, x: f64, z: f64, columns: usize, rows: usize) -> Vec<u64> {
    let read = GroundRead {
        x_mm: (x * 1000.0) as i64,
        z_mm: (z * 1000.0) as i64,
        cell_mm: 8000,
        columns,
        rows,
    };
    let mut out = vec![0u64; columns * rows];
    let access = *s.world.resource::<GroundStoreAccess>();
    (access.read)(&s.world, store, &read, &mut out);
    out
}

#[test]
fn an_amount_taken_from_100_cells_reaches_another_store_with_both_ledgers_exact() {
    // 80 m of ground: 10 x 10 cells of 8 m.
    let text = scene(
        plain(
            80,
            stores_of(vec![store("ore", 500, 0, 0, &[]), store("sack", 0, 0, 0, &[100])]),
        ),
        None,
        Vec::new(),
    );
    let mut s = sim(&text);
    s.run(1);
    let info = stores::info(&mut s.world, 1).unwrap();
    assert_eq!(info.stores[0].started, 50_000, "{info:?}");
    assert_eq!(info.stores[0].cells_per_tile, [10, 10]);
    // A circle that holds every cell centre.
    let moved = stores::edit(
        &mut s.world,
        Some(1),
        &edit(StoreEditMode::Move, "ore", "sack", 40.0, 40.0, 60.0, 137),
    )
    .unwrap();
    assert_eq!(moved, 13_700);
    // Take more than a cell holds and give past the cap: only what is there or fits moves.
    let took = stores::edit(
        &mut s.world,
        Some(1),
        &edit(StoreEditMode::Take, "ore", "", 4.0, 4.0, 0.0, 9_999),
    )
    .unwrap();
    assert_eq!(took, 363);
    let gave = stores::edit(
        &mut s.world,
        Some(1),
        &edit(StoreEditMode::Give, "sack", "", 4.0, 4.0, 0.0, 9_999),
    )
    .unwrap();
    assert_eq!(gave, 1000 - 137);
    let info = stores::info(&mut s.world, 1).unwrap();
    let (ore, sack) = (&info.stores[0], &info.stores[1]);
    assert_eq!((ore.started, ore.given, ore.taken), (50_000, 0, 13_700 + 363));
    assert_eq!((sack.started, sack.given, sack.taken), (0, 13_700 + 863, 0));
    assert_eq!(ore.total, ore.loaded_sum);
    assert_eq!(sack.total, sack.loaded_sum);
    assert_eq!(ore.loaded_sum + sack.loaded_sum, 50_000 - 363 + 863);
    // The sack crossed 100 in each of the 100 cells: 32 events this tick, the rest counted.
    s.run(1);
    let log = s.world.resource::<EventLog>();
    let crossed = log
        .events
        .iter()
        .filter(|e| e.kind == "ground_store_crossed")
        .count();
    assert_eq!(crossed, stores::MAX_EVENTS);
    assert_eq!(stores::info(&mut s.world, 1).unwrap().dropped_events, 100 - 32);
    // The ledgers and amounts are scene state.
    let c = component(&mut s);
    assert_eq!(c.ledgers[1].given, 13_700 + 863);
    assert_eq!(c.tiles.len(), 1);
    assert_eq!(c.tiles[0].amounts.len(), 2);
    // A snapshot restores the same amounts and hash.
    let snap = s.save_state();
    let mut b = sim(&text);
    b.restore(&snap).unwrap();
    assert_eq!(
        amounts(&s, "ore", 0.0, 0.0, 10, 10),
        amounts(&b, "ore", 0.0, 0.0, 10, 10)
    );
    assert_eq!(s.state_hash(), b.state_hash());
    s.run(10);
    b.run(10);
    assert_eq!(s.state_hash(), b.state_hash());
}

#[test]
fn a_tile_that_unloads_and_loads_keeps_its_amounts_and_bytes() {
    // 8 x 8 tiles of 64 m; the walker starts in tile (1, 1) and walks +X at 30 m/s.
    let text = scene(
        tiled(8, true, stores_of(vec![store("snow", 40, 0, 0, &[])])),
        Some(([96.0, 96.0], [30.0, 0.0])),
        Vec::new(),
    );
    let mut s = sim(&text);
    s.run(7);
    stores::edit(
        &mut s.world,
        Some(1),
        &edit(StoreEditMode::Give, "snow", "", 96.0, 96.0, 20.0, 300),
    )
    .unwrap();
    let before = amounts(&s, "snow", 64.0, 64.0, 8, 8);
    assert!(before.contains(&340) && before.contains(&40), "{before:?}");
    let saved = component(&mut s)
        .tiles
        .into_iter()
        .find(|t| (t.x, t.z) == (1, 1))
        .unwrap();
    s.run(600);
    assert_eq!(
        amounts(&s, "snow", 64.0, 64.0, 8, 8),
        vec![0; 64],
        "tile (1, 1) unloaded"
    );
    let w = entity(&mut s, 100);
    s.world.get_mut::<engine_core::builtin::Velocity>(w).unwrap().x = -30.0;
    s.run(600);
    assert_eq!(
        amounts(&s, "snow", 64.0, 64.0, 8, 8),
        before,
        "unload and load: same amounts"
    );
    let again = component(&mut s)
        .tiles
        .into_iter()
        .find(|t| (t.x, t.z) == (1, 1))
        .unwrap();
    assert_eq!(again, saved, "same strings, so the same state hash");
    let info = stores::info(&mut s.world, 1).unwrap();
    // Every tile visited was made once: its start counted once.
    assert_eq!(info.stores[0].started, info.tiles_made as u64 * 64 * 40);
}

#[test]
fn ten_changed_tiles_save_as_ten_parts() {
    let text = scene(
        tiled(4, false, stores_of(vec![store("ore", 0, 0, 0, &[])])),
        None,
        Vec::new(),
    );
    let mut s = sim(&text);
    s.run(1);
    for t in 0..10u32 {
        let (x, z) = (f64::from(t % 4) * 64.0 + 20.0, f64::from(t / 4) * 64.0 + 20.0);
        stores::edit(
            &mut s.world,
            Some(1),
            &edit(StoreEditMode::Give, "ore", "", x, z, 0.0, 5),
        )
        .unwrap();
    }
    let whole = s.snapshot();
    let mut cut: Scene = whole.clone();
    let mut parts = Vec::new();
    (stores::PARTS.split)(&mut cut, &mut parts);
    assert_eq!(parts.len(), 10);
    assert_eq!(parts[0].key, "1_0_0");
    assert!(parts.iter().all(|p| engine_core::parts::valid_name(&p.key, 64)));
    let migrate = engine_core::parts::PartMigrate {
        current: 1,
        run: &|_, _| Ok(()),
    };
    (stores::PARTS.join)(&mut cut, parts, &migrate).unwrap();
    assert_eq!(cut.to_text(), whole.to_text());
    let stray = engine_core::parts::Part {
        key: "1_9_9".into(),
        version: 1,
        bytes: b"ore:AA".to_vec(),
    };
    assert!((stores::PARTS.join)(&mut cut, vec![stray], &migrate).is_err());
}

#[test]
fn spreading_reaches_the_same_state_on_one_and_four_threads() {
    let text = scene(
        tiled(2, false, stores_of(vec![store("water", 0, 128, 0, &[])])),
        None,
        Vec::new(),
    );
    let run = |threads: usize| {
        let mut s = sim(&text);
        s.world.insert_resource(engine_jobs::Jobs::with_threads(threads));
        s.run(1);
        // A heap in one corner of tile (0, 0), next to tile (1, 0).
        stores::edit(
            &mut s.world,
            Some(1),
            &edit(StoreEditMode::Give, "water", "", 60.0, 30.0, 0.0, 1000),
        )
        .unwrap();
        s.run(stores::SPREAD_PERIOD * 40);
        let info = stores::info(&mut s.world, 1).unwrap();
        assert_eq!(
            info.stores[0].loaded_sum, 1000,
            "spreading makes and loses nothing"
        );
        (amounts(&s, "water", 0.0, 0.0, 16, 16), s.state_hash())
    };
    let (one, h1) = run(1);
    let (four, h4) = run(4);
    assert_eq!(one, four);
    assert_eq!(h1, h4);
    // It spread into the next tile, and evened out.
    assert!(one[8] > 0, "{one:?}");
    assert!(one.iter().max().unwrap() < &200);
}

#[test]
fn water_soaked_into_the_ground_and_drawn_back_loses_nothing() {
    // 64 m of flat ground, a fluid field over it reading the ground, a soil store of litres.
    let field = json!({"id": 2, "name": "water", "components": {
        "FluidField": {
            "types": "", "cells": {"x": 32, "z": 32}, "cell_mm": 2000, "layers": 1,
            "ground": {"Ground": {"detail": 1}}, "edges": "Closed", "every": 1, "chunks": []
        },
        "Transform": at([0.0, 0.0, 0.0])
    }});
    let text = scene(
        plain(64, stores_of(vec![store("soil", 0, 0, 1000, &[])])),
        None,
        vec![field],
    );
    let mut s = sim(&text);
    s.run(1);
    let region = engine_fluid::Region::Circle {
        x: 32.0,
        z: 32.0,
        r: 20.0,
    };
    let poured = engine_fluid::add(&mut s.world, None, "water", region, 40_000_000).unwrap();
    assert_eq!(poured, 40_000_000);
    s.run(30);
    let fluid = |s: &Sim| {
        let l = s.world.resource::<engine_fluid::FluidLedger>();
        let (a, r) = l.get(2, "water");
        a - r
    };
    let held = |s: &mut Sim| stores::info(&mut s.world, 1).unwrap().stores[0].total * 1000;
    let soaked = stores::edit(
        &mut s.world,
        None,
        &edit(StoreEditMode::Soak, "soil", "", 32.0, 32.0, 16.0, 300),
    )
    .unwrap();
    assert!(soaked > 0);
    assert_eq!(fluid(&s) + held(&mut s), 40_000_000);
    s.run(30);
    let back = stores::edit(
        &mut s.world,
        None,
        &edit(StoreEditMode::Spring, "soil", "", 32.0, 32.0, 16.0, 1000),
    )
    .unwrap();
    assert_eq!(back, soaked);
    assert_eq!(fluid(&s) + held(&mut s), 40_000_000);
    assert_eq!(held(&mut s), 0);
}

#[test]
fn a_scene_without_stores_gets_nothing_and_bad_stores_are_refused() {
    let mut s = sim(&scene(plain(16, stores_of(vec![])), None, Vec::new()));
    s.run(1);
    assert!(stores::info(&mut s.world, 1).unwrap().stores.is_empty());
    let mut bare = sim(
        &json!({"format": "marionette.scene", "version": 1, "resources": {}, "entities": []}).to_string(),
    );
    bare.run(1);
    assert!(!bare.world.contains_resource::<stores::StoreWorld>());
    assert!(!bare.world.contains_resource::<GroundStoreAccess>());
    // A cell that is not a whole multiple of the terrain's is refused at load.
    let mut bad = store("ore", 0, 0, 0, &[]);
    bad["cell_mm"] = json!(2500);
    let mut s = sim(&scene(plain(16, stores_of(vec![bad])), None, Vec::new()));
    s.run(1);
    assert!(stores::info(&mut s.world, 1).is_none());
    let log = s.world.resource::<EventLog>();
    assert!(
        log.events
            .iter()
            .any(|e| e.kind == "terrain_error" && e.detail["code"] == engine_terrain::codes::STORE)
    );
}

/// A radius from a script far larger than the ground costs only the ground's cells: the edit
/// of the whole 80 m ground with a 1,000 km circle finishes at once and moves every cell.
#[test]
fn a_huge_radius_walks_only_the_ground() {
    let text = scene(
        plain(80, stores_of(vec![store("ore", 500, 0, 0, &[])])),
        None,
        Vec::new(),
    );
    let mut s = sim(&text);
    s.run(1);
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let took = stores::edit(
            &mut s.world,
            Some(1),
            &edit(StoreEditMode::Take, "ore", "", 40.0, 40.0, 1.0e6, 1),
        );
        let _ = tx.send(took);
    });
    let took = rx.recv_timeout(std::time::Duration::from_secs(20)).unwrap();
    assert_eq!(took.unwrap(), 100);
}
