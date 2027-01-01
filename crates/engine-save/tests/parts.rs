//! Saves in parts (package SHP-10, decision 0623): a world of 10,000 parts with ten changed
//! writes ten parts and a manifest; a crash after any write step leaves a save that loads as
//! the old one or the new one; a missing part falls back to the backup; a world that splits
//! nothing writes the same single file as before.

use bevy_ecs::prelude::*;
use bevy_reflect::Reflect;
use engine_core::module::{Module, Modules};
use engine_core::parts::{Part, PartFns, PartMigrate};
use engine_core::registry::Registry;
use engine_core::scene::Scene;
use engine_core::{Errors, Sim};
use engine_save::format::SaveFile;
use engine_save::{Pending, SaveInfo, SaveModule, SaveStore, codes};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

/// A stand-in for a module with large state: one string per tile, each a part.
#[derive(Resource, Reflect, Debug, Clone, Default, PartialEq)]
struct Tiles {
    tiles: Vec<String>,
}

fn tiles(scene: &mut Scene) -> Option<&mut Vec<Value>> {
    scene.resources.get_mut("Tiles")?.get_mut("tiles")?.as_array_mut()
}

fn split(scene: &mut Scene, out: &mut Vec<Part>) {
    for (i, t) in tiles(scene).into_iter().flatten().enumerate() {
        if let Value::String(s) = t {
            out.push(Part {
                key: format!("t{i}"),
                version: 0,
                bytes: std::mem::take(s).into_bytes(),
            });
        }
    }
}

fn join(scene: &mut Scene, parts: Vec<Part>, _: &PartMigrate) -> engine_core::Result<()> {
    let list = tiles(scene).ok_or_else(|| Errors::from(engine_core::Diagnostic::error("t", "no tiles")))?;
    for p in parts {
        let i: usize = p.key[1..]
            .parse()
            .map_err(|_| engine_core::Diagnostic::error("t", "key"))?;
        list[i] = Value::String(
            String::from_utf8(p.bytes).map_err(|_| engine_core::Diagnostic::error("t", "utf8"))?,
        );
    }
    Ok(())
}

struct TileModule;

impl Module for TileModule {
    fn name(&self) -> &'static str {
        "tiles"
    }
    fn register(&self, r: &mut Registry) {
        r.register_resource::<Tiles>();
        r.add_parts(PartFns {
            name: "tiles",
            split,
            join,
        });
    }
}

fn scene(n: usize) -> String {
    let mut resources = json!({ "FixedStep": { "dt": 0.016666668 },
        "SaveFormat": { "game": "g", "version": 1, "autosave_every": 0, "autosave_slots": 1, "migrations": "" } });
    if n > 0 {
        let list: Vec<String> = (0..n)
            .map(|i| format!("tile {i}: {}", "ground ".repeat(8)))
            .collect();
        resources["Tiles"] = json!({ "tiles": list });
    }
    json!({ "format": "marionette.scene", "version": 1, "resources": resources,
        "entities": [ { "id": 1, "name": "a", "components": {
            "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
            "Velocity": { "x": 0.0, "y": 0.0, "z": 0.0 },
            "RandomImpulse": { "strength": 0.5 } } } ] })
    .to_string()
}

fn sim(dir: &Path, n: usize) -> Sim {
    let modules: Modules = Arc::new(vec![
        Box::new(TileModule) as Box<dyn Module>,
        Box::new(SaveModule::default()),
    ]);
    Sim::with_modules(&scene(n), None, 7, modules, dir.to_path_buf()).unwrap()
}

fn change(s: &mut Sim, which: impl IntoIterator<Item = usize>, tag: &str) {
    let mut t = s.world.resource_mut::<Tiles>();
    for i in which {
        t.tiles[i] = format!("tile {i} changed {tag}");
    }
}

fn file(s: &mut Sim) -> SaveFile {
    Pending::capture(s, SaveInfo::default())
        .into_file(s.registry(), 0)
        .unwrap()
}

fn part_files(store: &SaveStore, slot: &str) -> usize {
    std::fs::read_dir(store.parts_path(slot)).map_or(0, |d| d.count())
}

#[test]
fn ten_thousand_parts_with_ten_changed_write_ten_parts_and_a_manifest() {
    let dir = engine_host::temp_dir("save-parts-10k").unwrap();
    let store = SaveStore::open(dir.path().join("saves")).unwrap();
    let mut a = sim(dir.path(), 10_000);
    a.run(5);
    let first = store.write_counted("w", &file(&mut a)).unwrap();
    assert_eq!(first.parts, 10_000);
    assert_eq!(part_files(&store, "w"), 10_000);

    a.run(5);
    change(&mut a, (0..10).map(|i| i * 997), "a");
    let t = Instant::now();
    let pending = Pending::capture(&mut a, SaveInfo::default());
    let capture_ms = t.elapsed().as_secs_f64() * 1000.0;
    let t = Instant::now();
    let f = pending.into_file(a.registry(), 0).unwrap();
    let second = store.write_counted("w", &f).unwrap();
    let write_ms = t.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(second.parts, 10, "ten parts and a manifest");
    // The backup still needs the ten old parts.
    assert_eq!(part_files(&store, "w"), 10_010);
    println!(
        "10,000 parts, 10 changed: capture {capture_ms:.2} ms (main thread), file and write {write_ms:.1} ms \
         (writer thread), manifest {} bytes, parts {} bytes",
        second.bytes, second.part_bytes
    );

    let mut b = sim(dir.path(), 10_000);
    let t = Instant::now();
    let loaded = engine_save::load(&mut b, &store, "w").unwrap();
    println!(
        "load of 10,000 parts: {:.1} ms",
        t.elapsed().as_secs_f64() * 1000.0
    );
    assert_eq!((loaded.tick, loaded.exact, loaded.recovered), (10, true, None));
    assert_eq!(a.state_hash(), b.state_hash());

    // Nothing changed: no part written; the ten parts only the old backup named are gone.
    assert_eq!(store.write_counted("w", &file(&mut a)).unwrap().parts, 0);
    assert_eq!(part_files(&store, "w"), 10_000);
    a.run(20);
    b.run(20);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn a_crash_after_any_write_step_leaves_the_old_save_or_the_new_one() {
    let dir = engine_host::temp_dir("save-parts-kill").unwrap();
    let mut a = sim(dir.path(), 40);
    a.run(3);
    let old = file(&mut a);
    let old_hash = a.state_hash();
    a.run(3);
    change(&mut a, [1, 7, 30], "new");
    let new = file(&mut a);
    let new_hash = a.state_hash();
    let mut steps = 0;
    for k in 0.. {
        let store = SaveStore::open(dir.path().join(format!("saves-{k}"))).unwrap();
        // An older save first, so the old one has a backup and parts to keep.
        store.write("s", &old).unwrap();
        store.write("s", &old).unwrap();
        let plan = store.plan_write("s", &new).unwrap();
        steps = plan.steps.len();
        store.run_plan(&plan, k).unwrap();
        let mut b = sim(dir.path(), 40);
        engine_save::load(&mut b, &store, "s").unwrap();
        let h = b.state_hash();
        assert!(
            h == old_hash || h == new_hash,
            "after step {k} of {steps}: a mixed save"
        );
        if k == 0 {
            assert_eq!(h, old_hash);
        }
        if k >= steps {
            assert_eq!(h, new_hash);
            break;
        }
    }
    // Three parts, a folder flush, the manifest's file, two renames, a flush.
    assert_eq!(steps, 8);
}

#[test]
fn a_missing_part_loads_the_backup_and_a_damaged_one_too() {
    let dir = engine_host::temp_dir("save-parts-missing").unwrap();
    let store = SaveStore::open(dir.path().join("saves")).unwrap();
    let mut a = sim(dir.path(), 20);
    a.run(2);
    store.write("s", &file(&mut a)).unwrap();
    let old_hash = a.state_hash();
    change(&mut a, [4], "x");
    let f = file(&mut a);
    store.write("s", &f).unwrap();
    let changed = f
        .parts
        .iter()
        .find(|p| p.info.key == "t4")
        .unwrap()
        .info
        .file_name();
    let path = store.parts_path("s").join(changed);
    std::fs::write(&path, b"damaged").unwrap();
    let mut b = sim(dir.path(), 20);
    let loaded = engine_save::load(&mut b, &store, "s").unwrap();
    assert!(loaded.recovered.unwrap().contains("checksum"));
    assert_eq!(b.state_hash(), old_hash);
    std::fs::remove_file(&path).unwrap();
    let mut c = sim(dir.path(), 20);
    assert!(
        engine_save::load(&mut c, &store, "s")
            .unwrap()
            .recovered
            .is_some()
    );
    assert_eq!(c.state_hash(), old_hash);
    // Deleting the slot takes its parts with it.
    assert!(store.delete("s").unwrap());
    assert!(!store.parts_path("s").exists());
}

#[test]
fn a_world_that_splits_nothing_writes_the_same_single_file_as_before() {
    let dir = engine_host::temp_dir("save-parts-none").unwrap();
    let store = SaveStore::open(dir.path().join("saves")).unwrap();
    let mut a = sim(dir.path(), 0);
    a.run(4);
    let f = file(&mut a);
    let snap = a.save_state();
    let plain = SaveFile::new(&snap, &engine_save::format_of(&a.world), SaveInfo::default(), 0).unwrap();
    assert_eq!(f.to_bytes().unwrap(), plain.to_bytes().unwrap());
    store.write("s", &f).unwrap();
    assert!(
        std::fs::read(store.path("s"))
            .unwrap()
            .starts_with(b"MARIONETTE-SAVE 1\n")
    );
    assert!(!store.parts_path("s").exists());
    let mut b = sim(dir.path(), 0);
    engine_save::load(&mut b, &store, "s").unwrap();
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn prepare_without_part_functions_refuses_a_save_in_parts() {
    let dir = engine_host::temp_dir("save-parts-prepare").unwrap();
    let store = SaveStore::open(dir.path().join("saves")).unwrap();
    let mut a = sim(dir.path(), 3);
    store.write("s", &file(&mut a)).unwrap();
    let (f, _) = store.read("s").unwrap();
    let e = engine_save::prepare(
        f,
        &engine_save::format_of(&a.world),
        &Default::default(),
        &["save"],
    )
    .unwrap_err();
    assert_eq!(e.0[0].code, codes::FORMAT);
}

/// A load hands the parsed scene to the world (decision 1004). The public text path stays,
/// and both give the same world.
#[test]
fn a_load_gives_the_same_world_as_restoring_the_snapshot_text() {
    let dir = engine_host::temp_dir("parsed-load").unwrap();
    let store = SaveStore::open(dir.path()).unwrap();
    let mut s = sim(dir.path(), 40);
    s.run(3);
    change(&mut s, [1, 7], "x");
    store.write("a", &file(&mut s)).unwrap();
    let saved = s.state_hash();

    let mut parsed = sim(dir.path(), 40);
    engine_save::load(&mut parsed, &store, "a").unwrap();
    let mut text = sim(dir.path(), 40);
    let (snap, _) = engine_save::read_for_load(&text, &store, "a").unwrap();
    assert!(
        snap.scene.contains("tile 7 changed x"),
        "the text is still there to read"
    );
    text.restore(&snap).unwrap();

    assert_eq!(parsed.state_hash(), saved);
    assert_eq!(text.state_hash(), saved);
    parsed.run(5);
    text.run(5);
    assert_eq!(parsed.state_hash(), text.state_hash());
}
