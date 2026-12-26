//! A requested load whose world is built on the build thread (decision 0918) answers with the
//! same input at the same tick, the same event and the same world as a load in place.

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
    json!({
        "format": "marionette.scene", "version": 1,
        "resources": { "FixedStep": { "dt": 0.016666668 },
            "SaveFormat": { "game": "g", "version": 1, "autosave_every": 0, "autosave_slots": 3, "migrations": "" } },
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
