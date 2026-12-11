//! Action sets (decision 0516, roadmap INP-5), end to end through the operations: a scene
//! starts with resource `ActionSets` listing the gameplay set, Space drives `jump` and not the
//! menu's `confirm` bound to the same key, a script switches sets on `pause` (an action of the
//! default set, so it always listens) while Space is held, and the run's recording replays to
//! the same hash and the same counts. Without the resource both actions read the key.
#![cfg(feature = "script")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCRIPT: &str = r#"
// Counts, on its own Position, the ticks `jump` is held (x) and the ticks `confirm` is held
// (y), and toggles the menu on each press of `pause`, counting the switches (z).
export function update(self: Entity): void {
  const p = self.get("Position") ?? { x: 0, y: 0, z: 0 };
  let { x, y, z } = p;
  if (engine.pressed("jump")) x += 1;
  if (engine.pressed("confirm")) y += 1;
  if (engine.justPressed("pause")) {
    const sets = engine.resource("ActionSets");
    const inMenu = sets !== undefined && sets.active.includes("menu");
    engine.setResource("ActionSets", { active: [inMenu ? "gameplay" : "menu"] });
    z += 1;
  }
  self.set("Position", { x, y, z });
}
"#;

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// A project folder: one counting entity, an action map where Space is `jump` in the gameplay
/// set and `confirm` in the menu set and Escape is `pause` in no set, and the script. With
/// `sets`, the scene starts with `ActionSets` listing them.
fn project(tag: &str, sets: Option<&[&str]>) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-action-sets-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let mut resources = json!({
        "FixedStep": { "dt": 0.016666668 },
        "InputConfig": { "action_map": "sets.actions.json" } });
    if let Some(active) = sets {
        resources["ActionSets"] = json!({ "active": active });
    }
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": resources,
        "entities": [ { "id": 1, "name": "counter", "components": {
            "Position": { "x": 0.0, "y": 0.0, "z": 0.0 },
            "Script": { "path": "sets-counter.ts" } } } ] });
    let map = json!({ "format": "marionette.input-map", "version": 1, "actions": {
        "jump": { "set": "gameplay", "bindings": [ { "input": "key:Space" } ] },
        "confirm": { "set": "menu", "bindings": [ { "input": "key:Space" } ] },
        "pause": { "bindings": [ { "input": "key:Escape" } ] } } });
    for (name, text) in [
        ("sets.scene.json", serde_json::to_string_pretty(&scene).unwrap()),
        ("sets.actions.json", serde_json::to_string_pretty(&map).unwrap()),
        ("sets-counter.ts", SCRIPT.to_string()),
    ] {
        std::fs::write(d.join(name), text).unwrap();
    }
    d
}

fn write_events(path: &Path, list: &[(u64, &str, f64)]) {
    let e: Vec<Value> = list
        .iter()
        .map(|(t, i, v)| json!({ "tick": t, "input": i, "value": v }))
        .collect();
    let v = json!({ "format": "marionette.input-events", "version": 1, "events": e });
    std::fs::write(path, serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

/// What a run ends with: the counts (jump ticks, confirm ticks, switches), the active sets
/// (`None` without the resource) and the state hash.
#[derive(Debug, PartialEq)]
struct End {
    counts: [f64; 3],
    active: Option<Value>,
    hash: String,
}

/// Runs 40 ticks with `input`; saves the recording to `record` when given.
fn run(d: &Path, input: &str, record: Option<&str>) -> End {
    let mut a = Agent::new(d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "sets.scene.json", "seed": 1, "ticks": 0, "input": input }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let end = call(&mut a, "session_step", json!({ "session": id, "ticks": 40 }));
    let errors = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    );
    assert_eq!(errors["events"], json!([]), "script errors");
    let e = call(&mut a, "observe_entity", json!({ "session": id, "id": 1 }));
    let p = &e["components"]["Position"];
    let counts = ["x", "y", "z"].map(|k| p[k].as_f64().unwrap());
    // The world saved back to a scene file carries the resource as the scene would.
    let saved = format!("end-{}.scene.json", input.trim_end_matches(".inputs.json"));
    call(&mut a, "session_save", json!({ "session": id, "scene": saved }));
    let scene: Value = serde_json::from_str(&std::fs::read_to_string(d.join(&saved)).unwrap()).unwrap();
    let active = scene["resources"]
        .get("ActionSets")
        .map(|r| Value::clone(&r["active"]));
    if let Some(path) = record {
        call(
            &mut a,
            "session_record_save",
            json!({ "session": id, "path": path }),
        );
    }
    End {
        counts,
        active,
        hash: end["state_hash"].as_str().unwrap().to_string(),
    }
}

/// Space is held from tick 2 to tick 20, Escape pressed at ticks 6 and 12 (menu opens, then
/// closes), and Space tapped again from tick 25 to 28.
const PRESSES: &[(u64, &str, f64)] = &[
    (2, "key:Space", 1.0),
    (6, "key:Escape", 1.0),
    (7, "key:Escape", 0.0),
    (12, "key:Escape", 1.0),
    (13, "key:Escape", 0.0),
    (20, "key:Space", 0.0),
    (25, "key:Space", 1.0),
    (28, "key:Space", 0.0),
];

#[test]
fn a_script_switches_sets_mid_press_and_the_recording_replays() {
    let d = project("switch", Some(&["gameplay"]));
    write_events(&d.join("switch.inputs.json"), PRESSES);
    let first = run(&d, "switch.inputs.json", Some("rec.inputs.json"));
    // Space is held 18 ticks (2..20) and then 3 (25..28): 21 ticks in all. Each press of
    // Escape switches sets once; the script sees it and switches during tick 6 (and 12), and
    // the input stage of the next tick gates by the new sets. So `confirm` reads the held key
    // for the 6 ticks 7..13 and `jump` for the other 15 (2..7, 13..20 and 25..28).
    assert_eq!(first.counts, [15.0, 6.0, 2.0], "{first:?}");
    assert_eq!(first.active, Some(json!(["gameplay"])), "{first:?}");
    // The recording holds the release of `jump` and the press of `confirm` on the switch tick.
    let rec: Value =
        serde_json::from_str(&std::fs::read_to_string(d.join("rec.inputs.json")).unwrap()).unwrap();
    let at = |tick: u64, action: &str| {
        rec["events"].as_array().unwrap().iter().find_map(|e| {
            (e["tick"].as_u64() == Some(tick) && e["action"].as_str() == Some(action))
                .then(|| e["value"].as_f64().unwrap())
        })
    };
    assert_eq!((at(7, "jump"), at(7, "confirm")), (Some(0.0), Some(1.0)), "{rec}");
    assert_eq!(
        (at(13, "jump"), at(13, "confirm")),
        (Some(1.0), Some(0.0)),
        "{rec}"
    );
    // Replayed from the recording alone (no keys), the run ends in the same state.
    let again = run(&d, "rec.inputs.json", None);
    assert_eq!(again, first);
}

#[test]
fn without_the_resource_both_sets_read_the_key_as_before() {
    let d = project("none", None);
    // Nobody presses pause, so the resource never exists: both actions read Space on every
    // tick it is held, as before action sets.
    write_events(
        &d.join("plain.inputs.json"),
        &[(2, "key:Space", 1.0), (20, "key:Space", 0.0)],
    );
    let plain = run(&d, "plain.inputs.json", Some("plain-rec.inputs.json"));
    assert_eq!(plain.counts, [18.0, 18.0, 0.0], "{plain:?}");
    assert_eq!(plain.active, None, "{plain:?}");
    assert_eq!(run(&d, "plain-rec.inputs.json", None), plain);
}
