//! Hands with any device (decisions 0517, 0518, roadmap INP-6), end to end through the
//! operations: one scenario (pick up a box, carry it round a wall, throw it at a target) with
//! a scripted mouse, a scripted pad and scripted tracked poses, each written by `input_script`;
//! each run's recording replays to its hash. A grab on the ground or on a crowd agent reaches
//! the hand's script with its kind, code grabs through `grab()`, `hand_state` reports it and
//! `hand_grab` with entity 0 lets go.
#![cfg(feature = "script")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const BOX: u64 = 3;
const TARGET: u64 = 5;
const HAND: u64 = 10;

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

fn fixed(id: u64, name: &str, p: [f64; 3], h: [f64; 3]) -> Value {
    json!({ "id": id, "name": name, "components": {
        "Transform": xform(p, [0.0, 0.0, 0.0, 1.0]), "Collider": cuboid(h),
        "RigidBody": { "kind": "Fixed", "linear_damping": 0.0, "angular_damping": 0.0,
                       "gravity_scale": 1.0, "lock_rotations": false } } })
}

/// The level: ground, a box at x = -3, a wall across x = 0 (|z| < 1.5), a target block at
/// x = 4, a camera above and in front looking down at it all, and `hand`.
fn scene(hand: Value, extra: Vec<Value>) -> Value {
    // 48 degrees down: the camera at (0, 10, 9) looks at the origin.
    let pitch = -(10.0f64 / 9.0).atan();
    let camera = json!({ "id": 1, "name": "camera", "components": {
        "Camera": { "clear_color": { "r": 0, "g": 0, "b": 0, "a": 1 },
                    "projection": { "Perspective": { "fov_y_degrees": 60.0, "near": 0.1, "far": 200.0 } } },
        "Transform": xform([0.0, 10.0, 9.0], [(pitch / 2.0).sin(), 0.0, 0.0, (pitch / 2.0).cos()]) } });
    let crate_box = json!({ "id": BOX, "name": "box", "components": {
        "Transform": xform([-3.0, 0.25, 0.0], [0.0, 0.0, 0.0, 1.0]),
        "Collider": cuboid([0.25, 0.25, 0.25]), "Grabbable": { "snap": false },
        "RigidBody": { "kind": "Dynamic", "linear_damping": 0.0, "angular_damping": 0.5,
                       "gravity_scale": 1.0, "lock_rotations": false } } });
    let mut entities = vec![
        camera,
        fixed(2, "ground", [0.0, -0.5, 0.0], [20.0, 0.5, 20.0]),
        crate_box,
        fixed(4, "wall", [0.0, 1.0, 0.0], [0.2, 1.0, 1.5]),
        fixed(TARGET, "target", [4.0, 0.5, 0.0], [0.5, 0.5, 0.5]),
        hand,
    ];
    entities.extend(extra);
    json!({ "format": "marionette.scene", "version": 1,
            "resources": {
                "FixedStep": { "dt": 0.016666668 },
                "PhysicsSettings": { "gravity": { "x": 0.0, "y": -9.81, "z": 0.0 }, "mode": "Dim3" } },
            "entities": entities })
}

fn hand(source: Value, reach: f64) -> Value {
    json!({ "id": HAND, "name": "hand", "components": {
        "Hand": { "source": source, "reach": reach, "strength": 8.0 } } })
}

fn project(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-hands-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn write_scene(d: &Path, scene: &Value) {
    std::fs::write(
        d.join("hands.scene.json"),
        serde_json::to_string_pretty(scene).unwrap(),
    )
    .unwrap();
}

/// The same moves for every device: take the box, carry it round the wall's near end, and
/// swing towards the target, letting go mid-swing.
fn moves(lift: f64, gaps: u64, throw: [f64; 2]) -> Vec<Value> {
    let g = |t: u64| t * gaps;
    vec![
        json!({ "tick": g(5), "hand": HAND, "aim": [-3.0, 0.25, 0.0] }),
        json!({ "tick": g(10), "hand": HAND, "grip": 1.0 }),
        json!({ "tick": g(20), "hand": HAND, "aim": [-3.0, lift, 2.5], "over": 30 }),
        json!({ "tick": g(60), "hand": HAND, "aim": [2.5, lift, 2.5], "over": 60 }),
        json!({ "tick": g(130), "hand": HAND, "aim": [throw[0], lift, throw[1]], "over": 6 }),
    ]
}

/// Runs the scene with `input` for `ticks`: the state hash, the box's x and z at each of
/// `probe` ticks, and the events of `kinds`; saves the run's recording to `record`.
fn run(
    d: &Path,
    input: &str,
    ticks: u64,
    probes: &[u64],
    record: Option<&str>,
) -> (String, Vec<[f64; 2]>, Vec<Value>) {
    let mut a = Agent::new(d, false);
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "hands.scene.json", "seed": 1, "ticks": 0, "input": input }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let mut at = 0;
    let mut path = Vec::new();
    for &p in probes {
        call(&mut a, "session_step", json!({ "session": id, "ticks": p - at }));
        at = p;
        let e = call(&mut a, "observe_entity", json!({ "session": id, "id": BOX }));
        let t = &e["components"]["Transform"]["translation"];
        path.push([t["x"].as_f64().unwrap(), t["z"].as_f64().unwrap()]);
    }
    let end = call(
        &mut a,
        "session_step",
        json!({ "session": id, "ticks": ticks - at }),
    );
    let errors = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    );
    assert_eq!(errors["events"], json!([]), "script errors");
    let mut events = Vec::new();
    for kind in ["hand_grab", "hand_release", "collision_started", "rumble"] {
        let got = call(
            &mut a,
            "observe_events",
            json!({ "session": id, "kind": kind, "limit": 100 }),
        );
        events.extend(got["events"].as_array().unwrap().iter().cloned());
    }
    if let Some(r) = record {
        call(&mut a, "session_record_save", json!({ "session": id, "path": r }));
    }
    (end["state_hash"].as_str().unwrap().to_string(), path, events)
}

/// The scenario for one device: written by `input_script`, run, checked, replayed.
fn scenario(tag: &str, scene_json: Value, steps: Vec<Value>, ticks: u64, probes: &[u64]) {
    let d = project(tag);
    write_scene(&d, &scene_json);
    let out = call(
        &mut Agent::new(&d, false),
        "input_script",
        json!({ "scene": "hands.scene.json", "path": "moves.inputs.json", "steps": steps }),
    );
    assert!(out["events"].as_u64().unwrap() > 10, "{out}");
    let (hash, path, events) = run(&d, "moves.inputs.json", ticks, probes, Some("rec.inputs.json"));
    let has = |kind: &str, f: &dyn Fn(&Value) -> bool| events.iter().any(|e| e["kind"] == kind && f(e));
    assert!(
        has("hand_grab", &|e| e["other"] == BOX
            && e["detail"]["grabbed"] == true),
        "{tag}: no grab of the box: {events:#?}"
    );
    // Round the wall: while crossing x = 0 the box is past the wall's end (z > 1.5).
    let crossing = path.iter().find(|p| p[0].abs() < 1.0);
    assert!(
        crossing.is_some_and(|p| p[1] > 1.5),
        "{tag}: the box did not go round the wall: {path:?}"
    );
    assert!(
        has("hand_release", &|e| e["other"] == BOX),
        "{tag}: no release: {events:#?}"
    );
    assert!(
        has("collision_started", &|e| {
            (e["entity"] == BOX && e["other"] == TARGET) || (e["entity"] == TARGET && e["other"] == BOX)
        }),
        "{tag}: the box did not hit the target: {path:?} {events:#?}"
    );
    // A pad hand's grab and impacts shake the pad (decision 0758); other hands add no rumble.
    let shakes = events
        .iter()
        .filter(|e| e["kind"] == "rumble")
        .collect::<Vec<_>>();
    if tag == "pad" {
        assert!(
            shakes
                .iter()
                .any(|e| e["detail"]["player"] == 0 && e["detail"]["low"].as_f64() > Some(0.0)),
            "{tag}: no rumble: {events:#?}"
        );
    } else {
        assert!(shakes.is_empty(), "{tag}: rumble without a pad hand: {shakes:#?}");
    }
    // The recording alone replays to the same hash.
    let (again, ..) = run(&d, "rec.inputs.json", ticks, probes, None);
    assert_eq!(again, hash, "{tag}: replay of the recording");
    let _ = std::fs::remove_dir_all(&d);
}

fn probes(until: u64) -> Vec<u64> {
    (1..until / 4).map(|i| i * 4).collect()
}

#[test]
fn a_scripted_mouse_carries_a_box_round_a_wall_and_throws_it_at_the_target() {
    let source = json!({ "Pointer": { "camera": 1, "grip": "grip", "trigger": "", "depth": "" } });
    // The swing ends on the ground before the target, so the hand does not rise over it.
    let mut steps = moves(0.3, 1, [3.4, 1.0]);
    steps.push(json!({ "tick": 136, "hand": HAND, "grip": 0.0 }));
    scenario(
        "mouse",
        scene(hand(source, 20.0), vec![]),
        steps,
        240,
        &probes(240),
    );
}

#[test]
fn a_scripted_pad_carries_a_box_round_a_wall_and_throws_it_at_the_target() {
    let source = json!({ "Pad": { "camera": 1, "aim_x": "aim_x", "aim_y": "aim_y",
                                  "grip": "grip", "trigger": "", "depth": "" } });
    // The pad's cursor moves at its own speed: the same moves, three times as far apart,
    // and the grip opens while the cursor still swings towards the target.
    let mut steps = moves(0.3, 3, [4.6, -0.6]);
    steps.push(json!({ "tick": 396, "hand": HAND, "grip": 0.0 }));
    scenario("pad", scene(hand(source, 20.0), vec![]), steps, 600, &probes(600));
}

#[test]
fn scripted_tracked_poses_carry_a_box_round_a_wall_and_throw_it_at_the_target() {
    let source = json!({ "Tracked": { "follow": 20, "grip": "grip", "trigger": "" } });
    let rig = json!({ "id": 21, "name": "rig", "components": {
        "Transform": xform([0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]), "XrRig": { "height_offset": 0.0 } } });
    let grip = json!({ "id": 20, "name": "grip", "components": {
        "Transform": xform([0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]),
        "XrTracked": { "rig": 21, "source": "RightGrip" } } });
    let mut steps = moves(0.6, 1, [4.6, -0.6]);
    steps.push(json!({ "tick": 136, "hand": HAND, "grip": 0.0 }));
    scenario(
        "tracked",
        scene(hand(source, 0.6), vec![rig, grip]),
        steps,
        240,
        &probes(240),
    );
}

const KIND_SCRIPT: &str = r#"export function update(self: Entity): void {
  if (engine.tick === 60) self.grab(3);
}
export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "hand_grab") {
    const d = m.detail as { kind: string; grabbed: boolean };
    engine.emit("grab_kind", { kind: d.kind, grabbed: d.grabbed });
  }
}
"#;

#[test]
fn a_grab_on_the_ground_or_a_crowd_agent_reaches_the_script_with_its_kind() {
    let d = project("kinds");
    std::fs::write(d.join("hand.ts"), KIND_SCRIPT).unwrap();
    let source = json!({ "Pointer": { "camera": 1, "grip": "grip", "trigger": "", "depth": "" } });
    let mut h = hand(source, 20.0);
    h["components"]["Script"] = json!({ "path": "hand.ts" });
    let agent = json!({ "id": 6, "name": "walker", "components": {
        "Transform": xform([3.0, 0.5, 3.0], [0.0, 0.0, 0.0, 1.0]), "Collider": cuboid([0.3, 0.5, 0.3]),
        "NavAgent": { "surface": 2, "goal": { "x": 3.0, "y": 0.0, "z": 3.0 }, "active": false, "speed": 1.0,
                      "acceleration": 4.0, "radius": 0.3, "height": 0.5, "arrive_distance": 0.2,
                      "drive": "Direct" } } });
    write_scene(&d, &scene(h, vec![agent]));
    let steps = json!([
        { "tick": 5, "hand": HAND, "aim": [-1.0, 0.0, 3.0] },
        { "tick": 10, "hand": HAND, "grip": 1.0 }, { "tick": 12, "hand": HAND, "grip": 0.0 },
        { "tick": 20, "hand": HAND, "aim": [3.0, 0.9, 3.0] },
        { "tick": 25, "hand": HAND, "grip": 1.0 }, { "tick": 27, "hand": HAND, "grip": 0.0 },
        { "tick": 40, "hand": HAND, "aim": [-3.0, 0.25, 0.0] },
    ]);
    let mut a = Agent::new(&d, false);
    call(
        &mut a,
        "input_script",
        json!({ "scene": "hands.scene.json", "path": "kinds.inputs.json", "steps": steps }),
    );
    let s = call(
        &mut a,
        "session_start",
        json!({ "scene": "hands.scene.json", "seed": 1, "ticks": 45, "input": "kinds.inputs.json" }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    // The cursor rests on the box: the hand points at a grabbable body.
    let st = call(&mut a, "hand_state", json!({ "session": id }));
    let target = &st["hands"][0]["target"];
    assert_eq!(
        (target["entity"].as_u64(), &target["kind"], &target["grabbable"]),
        (Some(BOX), &json!("body"), &json!(true)),
        "{st}"
    );
    // The script grabs the box from code at tick 60; it is held without a grip.
    call(&mut a, "session_step", json!({ "session": id, "ticks": 30 }));
    let st = call(&mut a, "hand_state", json!({ "session": id, "hand": HAND }));
    assert_eq!(st["hands"][0]["holding"], BOX, "{st}");
    let errors = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "script_error" }),
    );
    assert_eq!(errors["events"], json!([]), "script errors");
    let got = call(
        &mut a,
        "observe_events",
        json!({ "session": id, "kind": "grab_kind", "limit": 10 }),
    );
    let kinds: Vec<(Value, Value)> = got["events"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| (e["detail"]["kind"].clone(), e["detail"]["grabbed"].clone()))
        .collect();
    assert_eq!(
        kinds,
        [
            (json!("ground"), json!(false)),
            (json!("agent"), json!(false)),
            (json!("body"), json!(true))
        ],
        "{got}"
    );
    // And lets go through the operation (entity 0).
    call(
        &mut a,
        "hand_grab",
        json!({ "session": id, "hand": HAND, "entity": 0 }),
    );
    call(&mut a, "session_step", json!({ "session": id, "ticks": 2 }));
    let st = call(&mut a, "hand_state", json!({ "session": id, "hand": HAND }));
    assert_eq!(st["hands"][0]["holding"], 0, "{st}");
    let _ = std::fs::remove_dir_all(&d);
}
