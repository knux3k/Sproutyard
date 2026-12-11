//! Hand gestures (decision 0609, roadmap INP-7), end to end through the operations: every
//! gesture of the first set is made by scripted tracked poses, a scripted pad and a scripted
//! mouse, each written by `input_script` from one gesture step, and reaches the hand's script
//! under the same name; each run's recording replays to its hash. A game's own template fires
//! from a tracked hand and a mouse; a slow strike and a one-handed clap do not fire (the near
//! miss of every gesture is a unit test in `engine-hands`); `hand_state` lists the latest.
#![cfg(feature = "script")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const HAND: u64 = 10;
const OTHER: u64 = 11;
const LOG: u64 = 4;
/// Ticks between two gesture steps (each fits in 120).
const GAP: u64 = 150;

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn xform(p: [f64; 3], q: [f64; 4]) -> Value {
    json!({ "translation": { "x": p[0], "y": p[1], "z": p[2] },
            "rotation": { "x": q[0], "y": q[1], "z": q[2], "w": q[3] },
            "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn cuboid(h: [f64; 3]) -> Value {
    json!({ "shape": { "Cuboid": { "half_extents": { "x": h[0], "y": h[1], "z": h[2] } } },
            "friction": 0.6, "restitution": 0.0, "density": 1.0, "sensor": false })
}

const SCRIPT: &str = r#"export function update(self: Entity): void {}
export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "hand_gesture") {
    const d = m.detail as { name: string; stage: string };
    if (d.stage === "done") engine.emit("seen", { name: d.name });
  }
}
"#;

fn gestures(pair: u64) -> Value {
    json!({ "pair": pair, "push": "push", "cup": "cup", "air": "air", "both": "both" })
}

/// Ground (top at y = 0), a camera above and in front looking down, a grabbable log to pull
/// apart, the game's templates, and `hands`.
fn scene(hands: Vec<Value>) -> Value {
    let pitch = -(10.0f64 / 9.0).atan();
    let camera = json!({ "id": 1, "name": "camera", "components": {
        "Camera": { "clear_color": { "r": 0, "g": 0, "b": 0, "a": 1 },
                    "projection": { "Perspective": { "fov_y_degrees": 60.0, "near": 0.1, "far": 200.0 } } },
        "Transform": xform([0.0, 10.0, 9.0], [(pitch / 2.0).sin(), 0.0, 0.0, (pitch / 2.0).cos()]) } });
    let ground = json!({ "id": 2, "name": "ground", "components": {
        "Transform": xform([0.0, -0.5, 0.0], [0.0, 0.0, 0.0, 1.0]), "Collider": cuboid([20.0, 0.5, 20.0]),
        "RigidBody": { "kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0,
                       "gravity_scale": 1.0, "lock_rotations": false } } });
    let log = json!({ "id": LOG, "name": "log", "components": {
        "Transform": xform([3.0, 0.25, 0.0], [0.0, 0.0, 0.0, 1.0]), "Collider": cuboid([0.06, 0.06, 0.06]),
        "Grabbable": { "snap": false } } });
    let mut entities = vec![camera, ground, log];
    entities.extend(hands);
    json!({ "format": "marionette.scene", "version": 1,
            "resources": {
                "FixedStep": { "dt": 0.016666668 },
                "PhysicsSettings": { "gravity": { "x": 0.0, "y": -9.81, "z": 0.0 }, "mode": "Dim3" },
                "GestureTemplates": { "templates": [
                    { "name": "vee", "hands": 1, "shape": "point", "band": "",
                      "path": [[-1.0, 1.0, 0.0], [0.0, -1.0, 0.0], [1.0, 1.0, 0.0]], "tolerance": 0 } ] } },
            "entities": entities })
}

fn screen_hand(source: Value) -> Vec<Value> {
    vec![json!({ "id": HAND, "name": "hand", "components": {
        "Hand": { "source": source, "reach": 30.0, "strength": 8.0 },
        "HandGestures": gestures(0), "Script": { "path": "hand.ts" } } })]
}

fn tracked_hands() -> Vec<Value> {
    let rig = json!({ "id": 22, "name": "rig", "components": {
        "Transform": xform([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]), "XrRig": { "height_offset": 0.0 } } });
    let grip = |id: u64, x: f64, side: &str| {
        json!({ "id": id, "name": side, "components": {
            "Transform": xform([x, 1.0, 3.0], [0.0, 0.0, 0.0, 1.0]),
            "XrTracked": { "rig": 22, "source": side } } })
    };
    let hand = |id: u64, follow: u64, pair: u64, script: bool| {
        let mut h = json!({ "id": id, "name": format!("hand{id}"), "components": {
            "Hand": { "source": { "Tracked": { "follow": follow, "grip": format!("grip{id}"),
                                                "trigger": format!("trigger{id}") } },
                      "reach": 0.3, "strength": 8.0 },
            "HandGestures": gestures(pair) } });
        if script {
            h["components"]["Script"] = json!({ "path": "hand.ts" });
        }
        h
    };
    vec![
        rig,
        grip(20, -0.3, "LeftGrip"),
        grip(21, 0.3, "RightGrip"),
        hand(HAND, 20, OTHER, true),
        hand(OTHER, 21, 0, false),
    ]
}

/// Where each gesture of the first set is made, in order.
fn places() -> Vec<(&'static str, [f64; 3])> {
    vec![
        ("press", [-2.0, 0.0, 1.0]),
        ("stroke", [-2.0, 0.0, -1.0]),
        ("poke", [-1.0, 0.0, 1.0]),
        ("pinch", [0.0, 1.0, 2.0]),
        ("scoop", [1.0, 0.0, 1.0]),
        ("draw", [0.0, 1.0, 0.0]),
        ("strike", [0.0, 1.0, 0.0]),
        ("fan", [0.0, 1.0, 0.0]),
        ("clap", [-1.0, 1.0, -1.0]),
        ("cup", [1.0, 1.0, -1.0]),
        ("wring", [-1.0, 1.5, 0.5]),
        ("pull_apart", [3.0, 0.25, 0.0]),
    ]
}

fn project(tag: &str, scene_json: &Value) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-gestures-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("hand.ts"), SCRIPT).unwrap();
    std::fs::write(
        d.join("g.scene.json"),
        serde_json::to_string_pretty(scene_json).unwrap(),
    )
    .unwrap();
    d
}

/// Runs the scene with `input` for `ticks`: the state hash and the names the script saw.
fn run(d: &Path, input: &str, ticks: u64, record: Option<&str>) -> (String, Vec<String>, Value) {
    let mut a = Agent::new(d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "g.scene.json", "seed": 1, "ticks": 0, "input": input }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let end = call(&mut a, "session_step", json!({ "session": id, "ticks": ticks }));
    let errors = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    );
    assert_eq!(errors["events"], json!([]), "script errors");
    let seen = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "seen", "limit": 100 }),
    );
    let names = seen["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["detail"]["name"].as_str().unwrap_or("").to_string())
        .collect();
    let state = call(&mut a, "hand_state", json!({ "session": id, "hand": HAND }));
    if let Some(r) = record {
        call(&mut a, "session_record_save", json!({ "session": id, "path": r }));
    }
    (end["state_hash"].as_str().unwrap().to_string(), names, state)
}

/// Every gesture step written by `input_script`, run; the names the script saw; the recording
/// replayed to the same hash.
fn perform(tag: &str, scene_json: Value, steps: Vec<Value>) -> Vec<String> {
    let d = project(tag, &scene_json);
    let out = call(
        &mut Agent::new(&d, false),
        "input_script",
        json!({ "scene": "g.scene.json", "path": "g.inputs.json", "steps": steps }),
    );
    let ticks = out["last_tick"].as_u64().unwrap() + 30;
    let (hash, names, state) = run(&d, "g.inputs.json", ticks, Some("rec.inputs.json"));
    assert!(state["hands"][0]["band"].is_string(), "{tag}: {state}");
    let (again, again_names, _) = run(&d, "rec.inputs.json", ticks, None);
    assert_eq!(again, hash, "{tag}: replay of the recording");
    assert_eq!(again_names, names, "{tag}: replay of the recording");
    let _ = std::fs::remove_dir_all(&d);
    names
}

fn first_set_steps() -> Vec<Value> {
    places()
        .iter()
        .enumerate()
        .map(|(i, (name, at))| {
            json!({ "tick": 20 + i as u64 * GAP, "hand": HAND, "gesture": name, "aim": at })
        })
        .collect()
}

fn expected() -> Vec<String> {
    places().iter().map(|(n, _)| n.to_string()).collect()
}

fn pointer() -> Value {
    json!({ "Pointer": { "camera": 1, "grip": "grip", "trigger": "trigger", "depth": "" } })
}

fn pad() -> Value {
    json!({ "Pad": { "camera": 1, "aim_x": "aim_x", "aim_y": "aim_y",
                     "grip": "grip", "trigger": "trigger", "depth": "" } })
}

#[test]
fn every_gesture_of_the_first_set_from_scripted_tracked_poses() {
    let names = perform("tracked", scene(tracked_hands()), first_set_steps());
    assert_eq!(names, expected());
}

#[test]
fn every_gesture_of_the_first_set_from_a_scripted_mouse() {
    let names = perform("mouse", scene(screen_hand(pointer())), first_set_steps());
    assert_eq!(names, expected());
}

#[test]
fn every_gesture_of_the_first_set_from_a_scripted_pad() {
    let names = perform("pad", scene(screen_hand(pad())), first_set_steps());
    assert_eq!(names, expected());
}

#[test]
fn a_template_of_the_game_fires_from_a_tracked_hand_and_a_mouse() {
    let steps = vec![json!({ "tick": 20, "hand": HAND, "gesture": "vee", "aim": [0.0, 1.0, 0.0] })];
    assert_eq!(
        perform("vee-tracked", scene(tracked_hands()), steps.clone()),
        ["vee"]
    );
    assert_eq!(
        perform("vee-mouse", scene(screen_hand(pointer())), steps),
        ["vee"]
    );
}

#[test]
fn a_slow_strike_and_a_one_handed_clap_do_not_fire() {
    // A fist swung at 1 m/s (a strike needs 2), then one open hand brought fast to a still one.
    let steps = vec![
        json!({ "tick": 10, "hand": HAND, "aim": [-0.4, 1.0, 0.0], "grip": 0.0, "trigger": 0.0 }),
        json!({ "tick": 15, "hand": HAND, "grip": 1.0, "trigger": 1.0 }),
        json!({ "tick": 20, "hand": HAND, "aim": [0.0, 1.0, 0.0], "over": 24 }),
        json!({ "tick": 60, "hand": HAND, "grip": 0.0, "trigger": 0.0 }),
        json!({ "tick": 70, "hand": OTHER, "aim": [0.6, 1.0, 0.0] }),
        json!({ "tick": 75, "hand": HAND, "aim": [0.4, 1.0, 0.0] }),
        json!({ "tick": 85, "hand": HAND, "aim": [0.585, 1.0, 0.0], "over": 3 }),
    ];
    let names = perform("near", scene(tracked_hands()), steps);
    assert!(names.is_empty(), "{names:?}");
}
