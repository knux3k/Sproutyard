//! Save games: exact continuation, crash safety, migration, autosave (decision 0076).

use engine_core::module::{Module, Modules};
use engine_core::{Errors, Sim};
use engine_save::format::SaveFile;
use engine_save::{
    Autosaver, Change, Migrations, Pending, SaveFormat, SaveInfo, SaveModule, SaveStore, SaveWriter, codes,
};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-save-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn scene(format: Option<serde_json::Value>) -> String {
    let mut resources = json!({ "FixedStep": { "dt": 0.016666668 } });
    if let Some(f) = format {
        resources["SaveFormat"] = f;
    }
    json!({
        "format": "marionette.scene", "version": 1, "resources": resources,
        "entities": [
            { "id": 1, "name": "a", "components": {
                "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
                "Velocity": { "x": 0.0, "y": 0.0, "z": 0.0 },
                "RandomImpulse": { "strength": 0.5 } } },
            { "id": 2, "name": "b", "components": {
                "Position": { "x": 1.0, "y": 2.0, "z": 3.0 },
                "Velocity": { "x": 0.1, "y": 0.0, "z": 0.0 },
                "Follow": { "gain": 1.5, "target": 1 } } }
        ]
    })
    .to_string()
}

fn format(game: &str, version: u32, every: u64, slots: u32, migrations: &str) -> serde_json::Value {
    json!({ "game": game, "version": version, "autosave_every": every,
            "autosave_slots": slots, "migrations": migrations })
}

fn sim_with(text: &str, dir: &Path, module: SaveModule) -> Result<Sim, Errors> {
    let modules: Modules = Arc::new(vec![Box::new(module) as Box<dyn Module>]);
    Sim::with_modules(text, None, 7, modules, dir.to_path_buf())
}

fn sim(text: &str, dir: &Path) -> Sim {
    sim_with(text, dir, SaveModule::default()).unwrap()
}

fn save(sim: &mut Sim, store: &SaveStore, slot: &str) {
    let file = Pending::capture(sim, SaveInfo::default())
        .into_file(sim.registry(), 0)
        .unwrap();
    store.write(slot, &file).unwrap();
}

#[test]
fn a_loaded_save_continues_exactly_as_if_never_saved() {
    let d = temp_dir("exact");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let text = scene(Some(format("g", 1, 0, 3, "")));
    let mut a = sim(&text, &d);
    a.run(50);
    save(&mut a, &store, "slot-1");
    a.run(50);
    let mut b = sim(&text, &d);
    let loaded = engine_save::load(&mut b, &store, "slot-1").unwrap();
    assert_eq!((loaded.tick, loaded.exact, loaded.recovered), (50, true, None));
    b.run(50);
    assert_eq!(a.state_hash(), b.state_hash());
}

#[test]
fn the_writer_thread_writes_what_save_state_holds_and_drop_finishes_every_save() {
    let d = temp_dir("writer");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let text = scene(None);
    let mut s = sim(&text, &d);
    let registry = Arc::new(engine_core::module::registry_with(s.modules()));
    let writer = SaveWriter::new(store.clone(), registry).unwrap();
    let mut expected = Vec::new();
    for i in 0..10 {
        s.run(3);
        expected.push(s.save_state().scene);
        writer
            .submit(&format!("s{i}"), Pending::capture(&mut s, SaveInfo::default()))
            .unwrap();
    }
    drop(writer);
    for (i, scene) in expected.iter().enumerate() {
        let (file, recovered) = store.read(&format!("s{i}")).unwrap();
        assert!(recovered.is_none());
        let (snap, _) = file.into_snapshot(&["save"]).unwrap();
        assert_eq!(&snap.scene, scene, "slot s{i}");
        assert_eq!(snap.tick, 3 * (i as u64 + 1));
    }
}

#[test]
fn a_newer_save_of_a_waiting_slot_replaces_the_waiting_one() {
    let d = temp_dir("replace");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let mut s = sim(&scene(None), &d);
    let registry = Arc::new(engine_core::module::registry_with(s.modules()));
    let writer = SaveWriter::new(store.clone(), registry).unwrap();
    for _ in 0..50 {
        s.step();
        writer
            .submit("auto-0", Pending::capture(&mut s, SaveInfo::default()))
            .unwrap();
    }
    writer.flush();
    let results = writer.take_results();
    assert_eq!(results.len() as u64 + writer.replaced(), 50);
    assert!(results.iter().all(|r| r.error.is_none()));
    assert_eq!(store.read("auto-0").unwrap().0.header.tick, 50);
}

#[test]
fn a_damaged_or_cut_off_slot_loads_its_backup() {
    let d = temp_dir("damaged");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let mut s = sim(&scene(None), &d);
    s.run(10);
    save(&mut s, &store, "main");
    s.run(10);
    save(&mut s, &store, "main");
    let path = store.path("main");
    let good = std::fs::read(&path).unwrap();

    // Cut off (power loss in the middle of a copy).
    std::fs::write(&path, &good[..good.len() / 2]).unwrap();
    let (file, recovered) = store.read("main").unwrap();
    assert_eq!(file.header.tick, 10);
    assert!(recovered.unwrap().contains("truncated"));

    // One flipped byte in the body.
    let mut bad = good;
    let last = bad.len() - 5;
    bad[last] ^= 0x20;
    std::fs::write(&path, &bad).unwrap();
    let (file, recovered) = store.read("main").unwrap();
    assert_eq!(file.header.tick, 10);
    assert!(recovered.unwrap().contains("checksum"));

    // No backup either: a clear error, never a half-loaded world.
    std::fs::remove_file(store.backup_path("main")).unwrap();
    let e = store.read("main").unwrap_err();
    assert_eq!(e.0[0].code, codes::CORRUPT);
    let e = store.read("never").unwrap_err();
    assert_eq!(e.0[0].code, codes::NOT_FOUND);
}

#[test]
fn a_crash_between_the_two_renames_leaves_the_old_save_loadable_and_the_next_start_cleans_up() {
    let d = temp_dir("crash");
    let dir = d.join("saves");
    let store = SaveStore::open(&dir).unwrap();
    let mut s = sim(&scene(None), &d);
    s.run(10);
    save(&mut s, &store, "main");
    // The state a crash after "old save -> backup" and before "temp -> save" leaves.
    std::fs::rename(store.path("main"), store.backup_path("main")).unwrap();
    let tmp = dir.join(".main.99999.tmp");
    std::fs::write(&tmp, b"half written").unwrap();
    let (file, recovered) = store.read("main").unwrap();
    assert_eq!(file.header.tick, 10);
    assert!(recovered.is_some());
    assert_eq!(store.sweep(Duration::ZERO), 1);
    assert!(!tmp.exists());
}

#[test]
fn slot_menus_read_only_headers_and_bad_names_and_large_meta_are_refused() {
    let d = temp_dir("list");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let mut s = sim(&scene(Some(format("g", 2, 0, 3, ""))), &d);
    s.run(5);
    let info = SaveInfo {
        label: "Gate".into(),
        meta: json!({ "chapter": 3 }),
    };
    let file = Pending::capture(&mut s, info).into_file(s.registry(), 1).unwrap();
    store.write("slot-1", &file).unwrap();
    std::fs::write(store.path("broken"), b"nope").unwrap();
    let list = store.list().unwrap();
    assert_eq!(list.len(), 2);
    assert!(list[0].problem.is_some() && list[0].slot == "broken");
    let h = list[1].header.as_ref().unwrap();
    assert_eq!(
        (h.game.as_str(), h.version, h.tick, h.label.as_str()),
        ("g", 2, 5, "Gate")
    );
    assert_eq!(h.meta["chapter"], 3);

    for bad in ["", "Slot", "../x", "a b", "-x", &"x".repeat(49)] {
        assert_eq!(
            store.write(bad, &file).unwrap_err().0[0].code,
            codes::BAD_SLOT,
            "{bad}"
        );
    }
    let big = SaveInfo {
        label: String::new(),
        meta: json!("x".repeat(20_000)),
    };
    let e = Pending::capture(&mut s, big)
        .into_file(s.registry(), 0)
        .unwrap_err();
    assert_eq!(e.0[0].code, codes::META);
    assert!(store.delete("slot-1").unwrap());
    assert!(!store.delete("slot-1").unwrap());
}

/// A version-1 save written by hand: its entity has `Speed` (later renamed `Velocity`) and
/// lacks `Position.z` (added in version 3).
fn old_save() -> SaveFile {
    let text = json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 }, "SaveFormat": format("g", 1, 0, 3, "") },
        "entities": [ { "id": 1, "components": {
            "Position": { "x": 1.0, "y": 2.0 },
            "Speed": { "x": 0.5, "y": 0.0, "z": 0.0 } } } ]
    })
    .to_string();
    let snap = engine_core::SimSnapshot {
        scene: text,
        tick: 40,
        rng: 9,
        modules: Default::default(),
    };
    let f = SaveFormat {
        game: "g".into(),
        version: 1,
        ..SaveFormat::default()
    };
    SaveFile::new(&snap, &f, SaveInfo::default(), 0).unwrap()
}

#[test]
fn old_saves_migrate_one_version_at_a_time_with_data_and_rust_steps() {
    let d = temp_dir("migrate");
    let store = SaveStore::open(d.join("saves")).unwrap();
    store.write("old", &old_save()).unwrap();
    let migrations = Migrations::new()
        .data(
            1,
            vec![Change::RenameType {
                from: "Speed".into(),
                to: "Velocity".into(),
            }],
        )
        .rust(2, |scene| {
            for e in &mut scene.entities {
                if let Some(p) = e.components.get_mut("Position") {
                    p["z"] = json!(-1.0);
                }
            }
            Ok(())
        });
    let text = scene(Some(format("g", 3, 0, 3, "")));
    let mut s = sim_with(&text, &d, SaveModule::with(migrations)).unwrap();
    let loaded = engine_save::load(&mut s, &store, "old").unwrap();
    assert_eq!(
        (loaded.from_version, loaded.to_version, loaded.exact),
        (1, 3, false)
    );
    assert_eq!(s.tick(), 40);
    let now = s.snapshot();
    let e = &now.entities[0].components;
    assert_eq!(e["Velocity"]["x"], 0.5);
    assert_eq!(e["Position"]["z"], -1.0);
    // The running game's format replaced the one in the save.
    assert_eq!(now.resources["SaveFormat"]["version"], 3);
}

#[test]
fn the_migrations_file_named_by_the_scene_is_used() {
    let d = temp_dir("migfile");
    let store = SaveStore::open(d.join("saves")).unwrap();
    store.write("old", &old_save()).unwrap();
    std::fs::write(
        d.join("game.migrations.json"),
        json!({ "steps": [
            { "from": 1, "changes": [ { "op": "rename_type", "from": "Speed", "to": "Velocity" } ] },
            { "from": 2, "changes": [ { "op": "set_field", "on": "Position", "field": "z", "value": 4.0 } ] }
        ] })
        .to_string(),
    )
    .unwrap();
    let text = scene(Some(format("g", 3, 0, 3, "game.migrations.json")));
    let mut s = sim(&text, &d);
    engine_save::load(&mut s, &store, "old").unwrap();
    assert_eq!(s.snapshot().entities[0].components["Position"]["z"], 4.0);

    // A missing file is a load error naming the field to fix.
    let bad = scene(Some(format("g", 3, 0, 3, "missing.json")));
    let e = sim_with(&bad, &d, SaveModule::default()).err().unwrap();
    assert_eq!(e.0[0].code, codes::IO);
}

#[test]
fn saves_of_another_game_or_a_newer_version_are_refused_and_the_world_is_untouched() {
    let d = temp_dir("refuse");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let mut newer = sim(&scene(Some(format("g", 5, 0, 3, ""))), &d);
    save(&mut newer, &store, "newer");
    let mut other = sim(&scene(Some(format("h", 1, 0, 3, ""))), &d);
    save(&mut other, &store, "other");

    let mut s = sim(&scene(Some(format("g", 2, 0, 3, ""))), &d);
    s.run(3);
    let before = s.state_hash();
    let e = engine_save::load(&mut s, &store, "newer").unwrap_err();
    assert_eq!(e.0[0].code, codes::NEWER);
    let e = engine_save::load(&mut s, &store, "other").unwrap_err();
    assert_eq!(e.0[0].code, codes::OTHER_GAME);
    // A version-2 game has no step from 1 for this save's `Speed`: validation fails.
    store.write("old", &old_save()).unwrap();
    assert!(engine_save::load(&mut s, &store, "old").is_err());
    assert_eq!(s.state_hash(), before);
}

#[test]
fn autosave_rotates_its_slots_and_save_requests_name_their_own() {
    let d = temp_dir("auto");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let mut s = sim(&scene(Some(format("g", 1, 10, 2, ""))), &d);
    let registry = Arc::new(engine_core::module::registry_with(s.modules()));
    let writer = SaveWriter::new(store.clone(), registry).unwrap();
    let mut auto = Autosaver::new(&s, &store);
    let mut queued = Vec::new();
    for t in 0..35 {
        s.step();
        if t == 14 {
            let tick = s.tick();
            s.world.resource_mut::<engine_core::EventLog>().push(
                tick,
                "save_request",
                None,
                None,
                json!({ "slot": "checkpoint", "label": "Gate" }),
            );
        }
        queued.extend(auto.after_step(&mut s, &writer).unwrap());
    }
    drop(writer);
    assert_eq!(queued, ["auto-0", "checkpoint", "auto-1", "auto-0"]);
    assert_eq!(store.read("auto-0").unwrap().0.header.tick, 30);
    assert_eq!(store.read("auto-1").unwrap().0.header.tick, 20);
    let cp = store.read("checkpoint").unwrap().0.header;
    assert_eq!((cp.tick, cp.label.as_str()), (15, "Gate"));
}

/// A store in memory (decision 0755) keeps the steps of a store on disk: a second write keeps
/// the first as the backup, a damaged slot loads from it, the slot list and delete see the
/// same files, and the names a page must copy to its storage are reported once.
#[test]
fn a_store_in_memory_keeps_backups_and_reports_its_changes() {
    let d = temp_dir("memory");
    let files = engine_save::MemoryFolder::new();
    let store = SaveStore::in_memory(files.clone());
    let text = scene(Some(format("g", 1, 0, 3, "")));
    let mut a = sim(&text, &d);
    a.run(10);
    save(&mut a, &store, "slot-1");
    a.run(10);
    save(&mut a, &store, "slot-1");
    assert_eq!(files.names(), ["slot-1.msave", "slot-1.msave.bak"]);
    // Every name the writes touched, temporary files included (the page deletes those).
    let changed = files.take_changed();
    assert!(changed.contains(&"slot-1.msave".to_string()), "{changed:?}");
    assert!(changed.contains(&"slot-1.msave.bak".to_string()), "{changed:?}");
    assert!(
        changed
            .iter()
            .all(|n| files.get(n).is_some() || n.ends_with(".tmp")),
        "{changed:?}"
    );
    assert!(files.take_changed().is_empty());
    let list = store.list().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0].header.as_ref().map(|h| h.tick), Some(20));
    assert!(list[0].has_backup);
    // A damaged slot file: the backup (tick 10) loads.
    files.restore("slot-1.msave", b"not a save".to_vec());
    let mut b = sim(&text, &d);
    let loaded = engine_save::load(&mut b, &store, "slot-1").unwrap();
    assert_eq!(loaded.tick, 10);
    assert!(loaded.recovered.is_some());
    // A temporary file left over is swept when the store opens.
    files.restore(".slot-2.msave.0.tmp", vec![1, 2, 3]);
    let again = SaveStore::in_memory(files.clone());
    assert!(!files.names().iter().any(|n| n.ends_with(".tmp")));
    assert!(again.delete("slot-1").unwrap());
    assert!(files.names().is_empty());
    assert_eq!(
        files.take_changed(),
        [".slot-2.msave.0.tmp", "slot-1.msave", "slot-1.msave.bak"]
    );
}

/// Names the page's storage did not keep (a failed transaction) are reported again, so the
/// next frame stores them; a later change to the same name is not lost either.
#[test]
fn names_the_page_could_not_store_are_reported_again() {
    let d = temp_dir("not-stored");
    let files = engine_save::MemoryFolder::new();
    let store = SaveStore::in_memory(files.clone());
    let mut a = sim(&scene(Some(format("g", 1, 0, 3, ""))), &d);
    a.run(10);
    save(&mut a, &store, "slot-1");
    let changed = files.take_changed();
    assert!(changed.contains(&"slot-1.msave".to_string()), "{changed:?}");
    assert!(files.take_changed().is_empty());
    files.not_stored(changed.clone()); // compared below
    assert_eq!(files.take_changed(), changed);
}

/// A writer on the calling thread (a page's, decision 0755) writes inside `submit`.
#[test]
fn a_writer_on_the_calling_thread_writes_at_once() {
    let d = temp_dir("on-caller");
    let files = engine_save::MemoryFolder::new();
    let store = SaveStore::in_memory(files.clone());
    let mut s = sim(&scene(None), &d);
    let registry = Arc::new(engine_core::module::registry_with(s.modules()));
    let writer = SaveWriter::on_caller(store, registry);
    s.run(5);
    writer
        .submit("a", Pending::capture(&mut s, SaveInfo::default()))
        .unwrap();
    assert_eq!(files.names(), ["a.msave"]);
    let results = writer.take_results();
    assert_eq!(results.len(), 1);
    assert_eq!((results[0].tick, results[0].error.as_deref()), (5, None));
}

#[test]
fn a_bad_slot_name_is_reported_once_and_stops_no_other_save() {
    let dir = temp_dir("bad-slot");
    let store = SaveStore::open(dir.join("saves")).unwrap();
    let mut s = sim(&scene(Some(format("g", 1, 0, 2, ""))), &dir);
    let registry = Arc::new(engine_core::module::registry_with(s.modules()));
    let writer = SaveWriter::new(store, registry).unwrap();
    let mut auto = Autosaver::new(&s, &writer.store().clone());
    s.step();
    let tick = s.tick();
    for slot in ["Slot 1", "ok"] {
        s.world.resource_mut::<engine_core::EventLog>().push(
            tick,
            "save_request",
            None,
            None,
            json!({ "slot": slot }),
        );
    }
    let e = auto.after_step(&mut s, &writer).unwrap_err();
    assert_eq!(e.0[0].code, codes::BAD_SLOT);
    s.step();
    assert_eq!(auto.after_step(&mut s, &writer).unwrap(), Vec::<String>::new());
    writer.flush();
    let written: Vec<String> = writer.take_results().into_iter().map(|r| r.slot).collect();
    assert_eq!(written, ["ok"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_value_that_would_not_load_again_keeps_the_last_save() {
    use engine_core::builtin::Position;
    let dir = temp_dir("nan");
    let store = SaveStore::open(dir.join("saves")).unwrap();
    let mut s = sim(
        &json!({"format": "marionette.scene", "version": 1, "resources": {},
            "entities": [{"id": 7, "components": {"Position": {"x": 1, "y": 2, "z": 3}}}]})
        .to_string(),
        &dir,
    );
    save(&mut s, &store, "a");
    let mut q = s.world.query::<&mut Position>();
    for mut p in q.iter_mut(&mut s.world) {
        p.y = f32::NAN;
    }
    let registry = engine_core::module::registry_with(s.modules());
    let e = Pending::capture(&mut s, SaveInfo::default())
        .into_file(&registry, 0)
        .unwrap_err();
    let d = &e.0[0];
    assert_eq!(
        (d.code, d.entity, d.component.as_deref(), d.field.as_deref()),
        (codes::VALUE, Some(7), Some("Position"), Some("y"))
    );
    // Through the writer: the write fails and the slot still loads what it had.
    let writer = SaveWriter::new(store.clone(), Arc::new(registry)).unwrap();
    writer
        .submit("a", Pending::capture(&mut s, SaveInfo::default()))
        .unwrap();
    writer.flush();
    assert!(writer.take_results()[0].error.is_some());
    engine_save::load(&mut s, &store, "a").unwrap();
    let mut q = s.world.query::<&Position>();
    assert_eq!(q.iter(&s.world).next().unwrap().y, 2.0);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A slot whose file is gone or unreadable but whose backup is good is listed with the
/// backup's header, since loading it loads the backup (decision 0881).
#[test]
fn a_slot_with_a_good_backup_is_listed_as_loadable() {
    let d = temp_dir("listed-backup");
    let store = SaveStore::open(d.join("saves")).unwrap();
    let mut s = sim(&scene(None), &d);
    s.run(10);
    save(&mut s, &store, "main");
    s.run(10);
    save(&mut s, &store, "main");
    // A crash between "old save -> backup" and "temp -> save" leaves only the backup.
    std::fs::remove_file(store.path("main")).unwrap();
    let info = store.info("main");
    assert_eq!(info.header.as_ref().map(|h| h.tick), Some(10), "{info:?}");
    assert!(info.problem.is_some());
    assert_eq!(store.read("main").unwrap().0.header.tick, 10);
}
