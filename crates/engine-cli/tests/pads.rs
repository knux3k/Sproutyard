//! Gamepads for local players (decision 0515, roadmap INP-4), end to end through the
//! operations: two scripted pads drive two characters through `p<slot>.<action>`, a dead zone
//! and a curve shape each stick, a script's rumble request reaches the event log, and the
//! run's recording replays to the same hash without any pad.
#![cfg(feature = "script")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCRIPT: &str = r#"
// One local player: the entity named "player-<slot>" walks with that slot's stick and, on the
// slot's jump, asks for a short rumble of its own pad.
export function update(self: Entity): void {
  const slot = Number((self.name ?? "player-0").slice(7));
  const p = "p" + slot + ".";
  self.set("Velocity", { x: engine.action(p + "move_x") * 3, y: 0, z: 0 });
  if (engine.justPressed(p + "jump")) {
    const last = engine.resource("RumbleRequest");
    const serial = last === undefined ? 1 : last.serial + 1;
    engine.setResource("RumbleRequest", { serial, player: slot, low: 0.75, high: 0.25, seconds: 0.5 });
  }
}
"#;

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn player(id: u64, x: f64) -> Value {
    json!({ "id": id, "name": format!("player-{}", id - 1), "components": {
        "Position": { "x": x, "y": 0.0, "z": 0.0 },
        "Velocity": { "x": 0.0, "y": 0.0, "z": 0.0 },
        "Script": { "path": "pads-player.ts" } } })
}

/// A project folder: two players, an action map with a dead zone and a curve on the stick, and
/// the script.
fn project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-pads-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    let scene = json!({ "format": "marionette.scene", "version": 1,
        "resources": {
            "FixedStep": { "dt": 0.016666668 },
            "InputConfig": { "action_map": "pads.actions.json" },
            "RumbleRequest": { "serial": 0, "player": 0, "low": 0.0, "high": 0.0, "seconds": 0.0 } },
        "entities": [player(1, 0.0), player(2, 10.0)] });
    let map = json!({ "format": "marionette.input-map", "version": 1, "actions": {
        "move_x": { "bindings": [
            { "input": "axis:LeftStickX", "dead_zone": 0.25, "curve": 2 },
            { "input": "key:KeyD" } ] },
        "jump": { "bindings": [ { "input": "pad:South" }, { "input": "key:Space" } ] } } });
    for (name, text) in [
        ("pads.scene.json", serde_json::to_string_pretty(&scene).unwrap()),
        ("pads.actions.json", serde_json::to_string_pretty(&map).unwrap()),
        ("pads-player.ts", SCRIPT.to_string()),
    ] {
        std::fs::write(d.join(name), text).unwrap();
    }
    d
}

fn events(list: &[(u64, &str, f64)]) -> Value {
    let e: Vec<Value> = list
        .iter()
        .map(|(t, i, v)| json!({ "tick": t, "input": i, "value": v }))
        .collect();
    json!({ "format": "marionette.input-events", "version": 1, "events": e })
}

fn write_json(path: &Path, v: &Value) {
    std::fs::write(path, serde_json::to_string_pretty(v).unwrap()).unwrap();
}

/// Runs 30 ticks; the x of both players, the rumble events and the state hash.
fn run(d: &Path, input: &str, record: Option<&str>) -> ([f64; 2], Vec<Value>, String) {
    let mut a = Agent::new(d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "pads.scene.json", "seed": 1, "ticks": 0, "input": input }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let end = call(&mut a, "session_step", json!({ "session": id, "ticks": 30 }));
    let errors = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    );
    assert_eq!(errors["events"], json!([]), "script errors");
    let mut x = |entity: u64| {
        let e = call(&mut a, "observe_entity", json!({ "session": id, "id": entity }));
        e["components"]["Position"]["x"].as_f64().unwrap()
    };
    let xs = [x(1), x(2)];
    let rumble = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "rumble" }),
    );
    if let Some(r) = record {
        call(&mut a, "session_record_save", json!({ "session": id, "path": r }));
    }
    (
        xs,
        rumble["events"].as_array().unwrap().clone(),
        end["state_hash"].as_str().unwrap().to_string(),
    )
}

#[test]
fn two_scripted_pads_drive_two_characters_with_their_own_dead_zones() {
    let d = project("two");
    write_json(
        &d.join("two.inputs.json"),
        &events(&[
            // Pad 0 is slot 0: full right from tick 2 on; its jump (tick 5) rumbles slot 0.
            (2, "p0:axis:LeftStickX", 1.0),
            (5, "p0:pad:South", 1.0),
            (6, "p0:pad:South", 0.0),
            // Pad 1 is slot 1: a stick inside the dead zone does nothing, then left, then
            // half way left, which the curve turns into a quarter of the speed.
            (2, "p1:axis:LeftStickX", 0.2),
            (10, "p1:axis:LeftStickX", -1.0),
            (20, "p1:axis:LeftStickX", -0.625),
            (22, "p1:pad:South", 1.0),
            // A keyboard press drives only the plain action: nobody here reads it.
            (3, "key:KeyD", 1.0),
        ]),
    );
    let (xs, rumble, hash) = run(&d, "two.inputs.json", Some("rec.inputs.json"));
    // Player 0: speed 3 per second, 1/60 s ticks, from tick 3 (the script reads the action
    // one tick later than the input stage sets it) to the end: it moved right a lot.
    assert!(xs[0] > 1.0, "player 0 at {}", xs[0]);
    // Player 1 started at 10 and moved left only after tick 10: at full speed for 10 ticks
    // (about 0.5), then at (0.625 - 0.25) / 0.75 = 0.5, squared: 0.25 of the speed.
    assert!(xs[1] < 10.0 && xs[1] > 9.0, "player 1 at {}", xs[1]);
    let again = |tick: u64| rumble.iter().filter(|e| e["tick"].as_u64() == Some(tick)).count();
    assert_eq!(rumble.len(), 2, "{rumble:?}");
    assert!(
        again(5) + again(6) == 1 && again(22) + again(23) == 1,
        "{rumble:?}"
    );
    let first = &rumble[0]["detail"];
    assert_eq!(first["player"], json!(0));
    assert_eq!(first["low"], json!(0.75));
    assert_eq!(first["high"], json!(0.25));
    assert_eq!(rumble[1]["detail"]["player"], json!(1));
    // The recording holds the players' actions, and replays without any pad to the same hash.
    let rec = std::fs::read_to_string(d.join("rec.inputs.json")).unwrap();
    assert!(rec.contains("p0.move_x") && rec.contains("p1.move_x"), "{rec}");
    let (xs2, rumble2, hash2) = run(&d, "rec.inputs.json", None);
    assert_eq!(hash2, hash);
    assert_eq!(xs2, xs);
    assert_eq!(rumble2.len(), 2);
}

#[test]
fn the_shaped_stick_moves_at_the_curve_speed() {
    let d = project("curve");
    // Only pad 1, half way (0.625): dead zone 0.25 then squared gives 0.25 of the speed.
    write_json(
        &d.join("c.inputs.json"),
        &events(&[(1, "p1:axis:LeftStickX", 0.625)]),
    );
    let (xs, rumble, _) = run(&d, "c.inputs.json", None);
    assert_eq!(xs[0], 0.0, "slot 0 never joined");
    // Ticks 1 to 29 move it: 29 ticks of 3 * 0.25 / 60.
    let expected = 10.0 + 29.0 * 3.0 * 0.25 / 60.0;
    assert!((xs[1] - expected).abs() < 0.01, "{} vs {expected}", xs[1]);
    assert!(rumble.is_empty());
}
