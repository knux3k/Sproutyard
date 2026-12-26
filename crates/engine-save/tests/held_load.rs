//! A requested load whose world is built on the build thread (decision 0918) answers with the
//! same input at the same tick, the same event and the same world as a load in place. Since
//! decision 0919 the slot is also read and migrated there, and F9's `SaveHost::load` goes the
//! same way.

use engine_core::module::{EventLog, Module, Modules};
use engine_core::{Sim, module::registry_with};
use engine_save::{Pending, SaveHost, SaveInfo, SaveModule, SaveStore};
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn temp_dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-held-load-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn scene() -> String {
    scene_of(1, "")
}

/// The scene as version `version` of the game, with its migrations file.
fn scene_of(version: u32, migrations: &str) -> String {
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 },
            "SaveFormat": { "game": "g", "version": version, "autosave_every": 0, "autosave_slots": 3, "migrations": migrations } },
        "entities": [
            { "id": 1, "name": "a", "components": {
                "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
                "Velocity": { "x": 0.0, "y": 0.0, "z": 0.0 },
                "RandomImpulse": { "strength": 0.5 } } }
        ]
    })
    .to_string()
}

fn modules() -> Modules {
    Arc::new(vec![Box::new(SaveModule::default()) as Box<dyn Module>])
}

/// A world at tick 60 with a save of tick 30 in `slot-1`, and its host.
fn setup(dir: &Path, hold: bool) -> (Sim, SaveHost) {
    let mods = modules();
    let mut sim = Sim::with_modules(&scene(), None, 7, Arc::clone(&mods), dir.to_path_buf()).unwrap();
    let mut host = SaveHost::open(dir.join("saves"), &sim, Arc::new(registry_with(&mods)), true).unwrap();
    host.hold_loads(hold);
    sim.run(30);
    let file = Pending::capture(&mut sim, SaveInfo::default())
        .into_file(sim.registry(), 0)
        .unwrap();
    SaveStore::open(dir.join("saves"))
        .unwrap()
        .write("slot-1", &file)
        .unwrap();
    sim.run(30);
    (sim, host)
}

fn ask(sim: &mut Sim, slot: &str) {
    let tick = sim.tick();
    sim.world
        .resource_mut::<EventLog>()
        .push(tick, "load_request", None, None, json!({ "slot": slot }));
}

/// Calls `after_step` like a frame loop until it answers (no tick runs meanwhile); returns
/// every input event it gave.
fn answered(sim: &mut Sim, host: &mut SaveHost) -> (Vec<engine_input::InputEvent>, u32) {
    let end = Instant::now() + Duration::from_secs(20);
    let mut frames = 0;
    let mut all = Vec::new();
    loop {
        let events = host.after_step(sim);
        let answer = events
            .iter()
            .any(|e| e.action.as_deref() == Some(engine_save::host::LOAD_ACTION));
        assert_eq!(
            answer,
            !host.loading(),
            "answered only once the world is in place"
        );
        all.extend(events);
        if !host.loading() {
            return (all, frames);
        }
        assert!(Instant::now() < end, "the load never ended");
        frames += 1;
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_held_load_answers_at_the_same_tick_as_a_load_in_place() {
    let (da, db) = (temp_dir("place"), temp_dir("held"));
    let (mut a, mut host_a) = setup(&da, false);
    let (mut b, mut host_b) = setup(&db, true);
    for slot in ["slot-1", "missing"] {
        ask(&mut a, slot);
        ask(&mut b, slot);
        let in_place = host_a.after_step(&mut a);
        let (held, _) = answered(&mut b, &mut host_b);
        assert_eq!(in_place, held, "slot {slot}");
        let answer = in_place
            .iter()
            .find(|e| e.action.as_deref() == Some(engine_save::host::LOAD_ACTION))
            .unwrap();
        // The saved tick, or for a missing slot the tick after the save that was loaded.
        assert_eq!(answer.tick, 30);
        let (la, lb) = (
            host_a.last_load.as_ref().unwrap(),
            host_b.last_load.as_ref().unwrap(),
        );
        assert_eq!((la.at, la.answer, &la.code), (lb.at, lb.answer, &lb.code));
        assert_eq!(a.tick(), b.tick());
        assert_eq!(a.state_hash(), b.state_hash());
        assert_eq!(
            serde_json::to_string(&a.events().events).unwrap(),
            serde_json::to_string(&b.events().events).unwrap()
        );
    }
    // The game goes on the same from there.
    a.run(40);
    b.run(40);
    assert_eq!(a.state_hash(), b.state_hash());
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

/// The events, tick, hash and event log a load leaves, for comparing two loads.
fn outcome(sim: &mut Sim, host: &SaveHost, events: &[engine_input::InputEvent]) -> String {
    let l = host.last_load.as_ref().unwrap();
    format!(
        "{events:?}|{}|{}|{:?}|{}|{}|{}",
        l.at,
        l.answer,
        l.code,
        sim.tick(),
        sim.state_hash(),
        serde_json::to_string(&sim.events().events).unwrap()
    )
}

#[test]
fn f9_with_held_loads_reads_on_the_build_thread_and_answers_at_the_same_tick() {
    let (da, db) = (temp_dir("f9-place"), temp_dir("f9-held"));
    let (mut a, mut host_a) = setup(&da, false);
    let (mut b, mut host_b) = setup(&db, true);
    for slot in ["slot-1", "missing"] {
        let in_place = host_a.load(&mut a, Some(slot));
        // Nothing is read on this thread: even a missing slot answers later.
        let now = host_b.load(&mut b, Some(slot));
        assert!(now.is_empty(), "slot {slot}: {now:?}");
        assert!(host_b.loading() && b.building());
        let (held, _) = answered(&mut b, &mut host_b);
        assert_eq!(
            outcome(&mut a, &host_a, &in_place),
            outcome(&mut b, &host_b, &held),
            "slot {slot}"
        );
    }
    // A slot name that could never be read is answered at once, as in place.
    let in_place = host_a.load(&mut a, Some("../x"));
    let held = host_b.load(&mut b, Some("../x"));
    assert!(!host_b.loading());
    assert_eq!(
        outcome(&mut a, &host_a, &in_place),
        outcome(&mut b, &host_b, &held)
    );
    a.run(40);
    b.run(40);
    assert_eq!(a.state_hash(), b.state_hash());
    let _ = std::fs::remove_dir_all(&da);
    let _ = std::fs::remove_dir_all(&db);
}

#[test]
fn a_held_load_migrates_an_old_save_as_a_load_in_place_does() {
    let mut results = Vec::new();
    for hold in [false, true] {
        let dir = temp_dir(if hold { "mig-held" } else { "mig-place" });
        // Version 1 of the game saves at tick 20.
        let mods = modules();
        let mut old = Sim::with_modules(&scene_of(1, ""), None, 7, Arc::clone(&mods), dir.clone()).unwrap();
        old.run(20);
        let file = Pending::capture(&mut old, SaveInfo::default())
            .into_file(old.registry(), 0)
            .unwrap();
        SaveStore::open(dir.join("saves"))
            .unwrap()
            .write("old", &file)
            .unwrap();
        // Version 2 moves every position up, and loads that save at tick 50.
        std::fs::write(
            dir.join("game.migrations.json"),
            json!({ "steps": [ { "from": 1, "changes": [
                { "op": "set_field", "on": "Position", "field": "z", "value": 4.0 } ] } ] })
            .to_string(),
        )
        .unwrap();
        let mut sim = Sim::with_modules(
            &scene_of(2, "game.migrations.json"),
            None,
            7,
            Arc::clone(&mods),
            dir.clone(),
        )
        .unwrap();
        let mut host = SaveHost::open(dir.join("saves"), &sim, Arc::new(registry_with(&mods)), true).unwrap();
        host.hold_loads(hold);
        sim.run(50);
        ask(&mut sim, "old");
        let events = if hold {
            answered(&mut sim, &mut host).0
        } else {
            host.after_step(&mut sim)
        };
        let loaded = host.last_load.as_ref().and_then(|l| l.loaded.clone()).unwrap();
        assert_eq!((loaded.tick, loaded.from_version, loaded.to_version), (20, 1, 2));
        results.push(outcome(&mut sim, &host, &events));
        let _ = std::fs::remove_dir_all(&dir);
    }
    assert_eq!(results[0], results[1]);
}

#[test]
fn no_save_is_written_while_a_load_is_built() {
    let d = temp_dir("save-during");
    let (mut sim, mut host) = setup(&d, true);
    let _ = host.load(&mut sim, Some("slot-1"));
    assert!(host.loading());
    assert!(host.save(&mut sim, "quick", "Quick save").is_err());
    let _ = answered(&mut sim, &mut host);
    assert!(host.save(&mut sim, "quick", "Quick save").is_ok());
    let _ = std::fs::remove_dir_all(&d);
}
