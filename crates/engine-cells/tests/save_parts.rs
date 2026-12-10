//! Kept cells written as save parts (package SHP-10, decision 0624): a save writes one part
//! per kept cell and only the cells that changed since the last save; a loaded world hashes
//! as it did; a part from an older save version is migrated as it loads.

use engine_cells::{CellsModule, InCell, WorldCellState};
use engine_core::Sim;
use engine_core::builtin::Position;
use engine_core::module::{Module, Modules};
use engine_core::scene::SceneId;
use engine_save::{Change, Migrations, Pending, SaveInfo, SaveModule, SaveStore};
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

const CELL: f32 = 100.0;

/// A rock in the middle of each of `n` by `n` cells.
fn write_cells(dir: &Path, n: i32) {
    let folder = dir.join("cells");
    std::fs::create_dir_all(&folder).unwrap();
    for x in 0..n {
        for z in 0..n {
            let (px, pz) = ((x as f32 + 0.5) * CELL, (z as f32 + 0.5) * CELL);
            let text = json!({ "format": "marionette.scene", "version": 1, "entities": [
                { "id": 1, "name": "rock", "components": { "Position": { "x": px, "y": 0.0, "z": pz } } }
            ] });
            std::fs::write(folder.join(format!("{x}_{z}.cell.json")), text.to_string()).unwrap();
        }
    }
}

fn scene(version: u32) -> String {
    json!({ "format": "marionette.scene", "version": 1,
        "resources": {
            "WorldCells": { "folder": "cells", "cell_m": CELL, "bands": [100.0], "lead": 0, "per_tick": 500 },
            "SaveFormat": { "game": "w", "version": version, "autosave_every": 0, "autosave_slots": 1, "migrations": "" }
        },
        "entities": [ { "id": 1, "name": "walker", "components": {
            "Position": { "x": 350.0, "y": 0.0, "z": 350.0 },
            "StreamAnchor": { "radius": 350.0, "keep": 0.0 } } } ] })
    .to_string()
}

fn sim(dir: &Path, version: u32, save: SaveModule) -> Sim {
    let modules: Modules = Arc::new(vec![Box::new(CellsModule) as Box<dyn Module>, Box::new(save)]);
    Sim::with_modules(&scene(version), None, 1, modules, dir.to_path_buf()).unwrap()
}

/// Moves the rock of cell (x, z) up by 1 m.
fn nudge(s: &mut Sim, x: i32, z: i32) {
    let mut q = s.world.query::<(&InCell, &mut Position)>();
    for (c, mut p) in q.iter_mut(&mut s.world) {
        if (c.x, c.z) == (x, z) {
            p.y += 1.0;
        }
    }
}

fn walk_to(s: &mut Sim, x: f32, z: f32) {
    let mut q = s.world.query::<(&SceneId, &mut Position)>();
    for (id, mut p) in q.iter_mut(&mut s.world) {
        if id.0 == 1 {
            (p.x, p.z) = (x, z);
        }
    }
    s.run(2);
}

fn save(s: &mut Sim, store: &SaveStore, slot: &str) -> engine_save::Written {
    let file = Pending::capture(s, SaveInfo::default())
        .into_file(s.registry(), 0)
        .unwrap();
    store.write_counted(slot, &file).unwrap()
}

/// Kept cells after nudging the rocks of `cells` and walking far away.
fn world_with_kept_cells(dir: &Path, cells: &[(i32, i32)]) -> Sim {
    write_cells(dir, 8);
    let mut s = sim(dir, 1, SaveModule::default());
    s.run(2);
    for &(x, z) in cells {
        nudge(&mut s, x, z);
    }
    walk_to(&mut s, 5000.0, 5000.0);
    assert_eq!(s.world.resource::<WorldCellState>().stored.len(), cells.len());
    s
}

#[test]
fn kept_cells_are_parts_and_a_save_writes_only_the_cells_that_changed() {
    let dir = engine_host::temp_dir("cells-parts").unwrap();
    let store = SaveStore::open(dir.path().join("saves")).unwrap();
    let mut a = world_with_kept_cells(dir.path(), &[(1, 1), (2, 5), (5, 1)]);
    let first = save(&mut a, &store, "slot-1");
    assert_eq!(first.parts, 3);
    // The manifest's scene holds no entities of kept cells; the parts do.
    let text = std::fs::read_to_string(store.path("slot-1")).unwrap();
    assert!(text.starts_with("MARIONETTE-SAVE 2\n"), "{}", &text[..40]);
    let at = text.find("WorldCellState").unwrap();
    assert!(
        text[at..].contains(r#""entities": """#),
        "{}",
        &text[at..(at + 600).min(text.len())]
    );
    // Unchanged: nothing but the manifest.
    assert_eq!(save(&mut a, &store, "slot-1").parts, 0);
    // One more kept cell: one part.
    walk_to(&mut a, 350.0, 350.0);
    nudge(&mut a, 3, 3);
    walk_to(&mut a, 5000.0, 5000.0);
    assert_eq!(a.world.resource::<WorldCellState>().stored.len(), 4);
    assert_eq!(save(&mut a, &store, "slot-1").parts, 1);

    let mut b = sim(dir.path(), 1, SaveModule::default());
    let loaded = engine_save::load(&mut b, &store, "slot-1").unwrap();
    assert_eq!(loaded.recovered, None);
    assert_eq!(a.state_hash(), b.state_hash());
    walk_to(&mut a, 350.0, 350.0);
    walk_to(&mut b, 350.0, 350.0);
    a.run(10);
    b.run(10);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn a_cell_part_from_an_older_save_version_is_migrated_as_it_loads() {
    let dir = engine_host::temp_dir("cells-parts-migrate").unwrap();
    let store = SaveStore::open(dir.path().join("saves")).unwrap();
    let mut a = world_with_kept_cells(dir.path(), &[(2, 2)]);
    save(&mut a, &store, "old");
    // Version 2 of the game sets every Position.y to 7.
    let migrations = Migrations::new().data(
        1,
        vec![Change::SetField {
            on: "Position".into(),
            field: "y".into(),
            value: json!(7.0),
            overwrite: true,
        }],
    );
    let mut b = sim(dir.path(), 2, SaveModule::with(migrations));
    let loaded = engine_save::load(&mut b, &store, "old").unwrap();
    assert_eq!((loaded.from_version, loaded.to_version), (1, 2));
    let kept = &b.world.resource::<WorldCellState>().stored[0];
    assert!(kept.entities.contains(r#""y":7.0"#), "{}", kept.entities);
    // The rock comes back from the migrated part.
    walk_to(&mut b, 350.0, 350.0);
    let mut q = b.world.query::<(&InCell, &Position)>();
    let ys: Vec<f32> = q
        .iter(&b.world)
        .filter(|(c, _)| (c.x, c.z) == (2, 2))
        .map(|(_, p)| p.y)
        .collect();
    assert_eq!(ys, vec![7.0]);
}
