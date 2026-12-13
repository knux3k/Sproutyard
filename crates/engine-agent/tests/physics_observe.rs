//! `observe_physics` (decision 0478) through the agent: counts on a planted pile, the ten
//! costliest bodies named by contact load, a joint counted, answers under 2 KB, the session's
//! hash untouched, and a clear error for a scene without physics.

use engine_agent::Agent;
use serde_json::{Value, json};

fn v(x: f64, y: f64, z: f64) -> Value {
    json!({ "x": x, "y": y, "z": z })
}

fn place(x: f64, y: f64, z: f64) -> Value {
    json!({ "translation": v(x, y, z), "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": v(1.0, 1.0, 1.0) })
}

fn body(kind: &str) -> Value {
    json!({ "kind": kind, "linear_damping": 0, "angular_damping": 0, "gravity_scale": 1, "lock_rotations": false })
}

fn collider(half: [f64; 3]) -> Value {
    json!({ "shape": { "Cuboid": { "half_extents": v(half[0], half[1], half[2]) } },
            "friction": 0.6, "restitution": 0, "density": 1, "sensor": false })
}

/// A floor, a tower of 12 cubes (ids 10 to 21) and a cube hung from the world by a rope (30).
fn project(physics: bool) -> (engine_host::TempDir, Agent) {
    let dir = engine_host::temp_dir("physics-observe").unwrap();
    let mut entities = vec![json!({ "id": 1, "components": {
        "Transform": place(0.0, -0.5, 0.0), "Collider": collider([20.0, 0.5, 20.0]), "RigidBody": body("Fixed") } })];
    for i in 0..12 {
        entities.push(json!({ "id": 10 + i, "components": {
            "Transform": place(0.0, 0.5 + 1.01 * i as f64, 0.0), "Collider": collider([0.5, 0.5, 0.5]),
            "RigidBody": body("Dynamic"), "Velocity": v(0.0, 0.0, 0.0) } }));
    }
    entities.push(json!({ "id": 30, "components": {
        "Transform": place(8.0, 3.0, 0.0), "Collider": collider([0.5, 0.5, 0.5]), "RigidBody": body("Dynamic"),
        "Velocity": v(0.0, 0.0, 0.0),
        "Joint": { "other": 0, "kind": { "Rope": { "max_length": 1.5 } }, "anchor": v(0.0, 0.0, 0.0),
                   "other_anchor": v(8.0, 4.0, 0.0), "collide_connected": false } } }));
    let mut resources = json!({});
    if physics {
        resources = json!({ "PhysicsSettings": { "mode": "Dim3", "gravity": v(0.0, -9.81, 0.0) } });
    }
    let scene =
        json!({ "format": "marionette.scene", "version": 1, "resources": resources, "entities": entities });
    std::fs::write(dir.path().join("main.scene.json"), scene.to_string()).unwrap();
    let agent = Agent::new(dir.path().to_path_buf(), false);
    (dir, agent)
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e:?}"))
}

#[test]
fn a_scene_run_counts_the_pile_and_names_its_costliest_bodies() {
    let (_dir, mut agent) = project(true);
    let out = call(
        &mut agent,
        "observe_physics",
        json!({ "scene": "main.scene.json", "ticks": 120 }),
    );
    let bytes = out.to_string().len();
    assert!(bytes < 2048, "{bytes} bytes: {out}");
    assert_eq!(out["dims"], 3, "{out}");
    assert_eq!(out["dynamic"], 13, "{out}");
    assert_eq!(out["fixed"], 1, "{out}");
    assert_eq!(out["joints"], 1, "{out}");
    assert!(out["pairs"].as_u64().unwrap() >= 12, "{out}");
    assert_eq!(out["tuning"]["substeps"], 4, "{out}");
    assert!(
        out["step_ms"].as_f64().unwrap() > 0.0,
        "a scene run is profiled: {out}"
    );
    let top = out["top"].as_array().unwrap();
    assert_eq!(top.len(), 10, "ten by default: {out}");
    // A tower cube touches the cubes above and below it; the top of the tower touches one.
    assert!((10..=21).contains(&top[0]["id"].as_u64().unwrap()), "{out}");
    assert_eq!(top[0]["pairs"], 2, "{out}");
    let two = call(
        &mut agent,
        "observe_physics",
        json!({ "scene": "main.scene.json", "ticks": 5, "top": 2 }),
    );
    assert_eq!(two["top"].as_array().unwrap().len(), 2);
}

#[test]
fn a_session_answers_without_moving_its_hash() {
    let (_dir, mut agent) = project(true);
    let start = |agent: &mut Agent| {
        let s = call(agent, "session_start", json!({ "scene": "main.scene.json" }));
        s["session"].as_str().unwrap().to_string()
    };
    let (watched, plain) = (start(&mut agent), start(&mut agent));
    call(
        &mut agent,
        "session_step",
        json!({ "session": watched, "ticks": 30 }),
    );
    let out = call(&mut agent, "observe_physics", json!({ "session": watched }));
    assert_eq!(out["dynamic"], 13, "{out}");
    assert!(out.get("step_ms").is_none(), "no profile was asked for: {out}");
    let a = call(
        &mut agent,
        "session_step",
        json!({ "session": watched, "ticks": 1 }),
    );
    let b = call(
        &mut agent,
        "session_step",
        json!({ "session": plain, "ticks": 31 }),
    );
    assert_eq!((&a["tick"], &a["state_hash"]), (&b["tick"], &b["state_hash"]));
}

#[test]
fn a_scene_without_physics_gets_a_clear_error() {
    let (_dir, mut agent) = project(false);
    let err = agent
        .call("observe_physics", json!({ "scene": "main.scene.json" }))
        .unwrap_err();
    let text = serde_json::to_string(&err).unwrap();
    assert!(text.contains("no physics world"), "{text}");
}
