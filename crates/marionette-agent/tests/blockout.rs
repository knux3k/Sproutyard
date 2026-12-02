//! WLD-6 (decision 0435): `blockout_add`, `entity_array`, `entity_align` and `scene_measure`
//! on a scene file and on a live session, and a 200-entity level built in under 20 calls with
//! every answer under 2 KB.

use marionette_agent::Agent;
use serde_json::{Value, json};
use std::path::PathBuf;

const SCENE: &str = "scenes/b.scene.json";

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("marionette-blockout-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    let out = agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e}"));
    assert!(
        out.to_string().len() < 2048,
        "{op} answer is {} bytes",
        out.to_string().len()
    );
    out
}

fn start(tag: &str) -> Agent {
    let mut agent = Agent::new(dir(tag), false);
    call(
        &mut agent,
        "scene_create",
        json!({ "scene": SCENE, "template": "empty" }),
    );
    agent
}

fn near(v: &Value, want: &[f64]) {
    let got: Vec<f64> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n.as_f64().unwrap())
        .collect();
    assert!(
        got.iter().zip(want).all(|(a, b)| (a - b).abs() < 1e-2),
        "{got:?} is not {want:?}"
    );
}

fn target(session: Option<&str>) -> Value {
    match session {
        Some(id) => json!({ "session": id }),
        None => json!({ "scene": SCENE }),
    }
}

fn with(t: &Value, mut v: Value) -> Value {
    for (k, x) in t.as_object().unwrap() {
        v[k] = x.clone();
    }
    v
}

/// The whole recipe against one target (file or session).
fn exercise(agent: &mut Agent, session: Option<&str>) {
    let t = target(session);
    let c = |agent: &mut Agent, op: &str, v: Value| call(agent, op, with(&t, v));

    // A floor, a wall run between two points, a ramp and stairs.
    let floor = c(
        agent,
        "blockout_add",
        json!({ "kind": "Box", "position": [0, -1, 0], "size": [40, 1, 40], "name": "floor" }),
    );
    let floor_id = floor["first_id"].as_u64().unwrap();
    near(&floor["bounds"]["max"], &[20.0, 0.0, 20.0]);

    let wall = c(
        agent,
        "blockout_add",
        json!({ "kind": "Wall", "position": [0, 0, 0], "size": [1, 3, 0.2], "to": [4, 0] }),
    );
    near(&wall["bounds"]["size"], &[4.0, 3.0, 0.2]);

    let ramp = c(
        agent,
        "blockout_add",
        json!({ "kind": "Ramp", "position": [10, 0, 0], "size": [2, 1, 4], "thickness": 0.2 }),
    );
    // Top face: ground at the near edge (z -2), 1 m at the far edge (z +2).
    let probe = c(
        agent,
        "scene_measure",
        json!({ "measure": { "Entity": { "id": ramp["first_id"] } } }),
    );
    assert!(probe["bounds"]["max"][1].as_f64().unwrap() > 0.99);

    let stairs = c(
        agent,
        "blockout_add",
        json!({ "kind": "Stairs", "position": [-10, 0, 0], "size": [2, 1, 5], "steps": 5 }),
    );
    assert_eq!(stairs["count"], 5);
    near(&stairs["bounds"]["max"], &[-9.0, 1.0, 2.5]);

    // A dry run changes nothing.
    let before = c(agent, "scene_measure", json!({ "measure": "Scene" }));
    let dry = c(
        agent,
        "blockout_add",
        json!({ "kind": "Cylinder", "position": [0, 0, 8], "size": [1, 2, 1], "dry_run": true }),
    );
    assert_eq!(dry["dry_run"], true);
    assert_eq!(c(agent, "scene_measure", json!({ "measure": "Scene" })), before);

    // A pillar, copied around a circle and along a grid.
    let pillar = c(
        agent,
        "blockout_add",
        json!({ "kind": "Cylinder", "position": [5, 0, 5], "size": [1, 2, 1], "name": "pillar" }),
    );
    let id = pillar["first_id"].as_u64().unwrap();
    let ring = c(
        agent,
        "entity_array",
        json!({ "id": id, "pattern": { "Circle": { "centre": [0, 3, 0], "radius": 6, "count": 8 } } }),
    );
    assert_eq!(ring["count"], 8);
    let grid = c(
        agent,
        "entity_array",
        json!({ "id": id, "pattern": { "Grid": { "counts": [5, 1, 4], "spacing": [3, 0, 3] } } }),
    );
    assert_eq!(grid["count"], 19);

    // Ground: sink the ring pillars off the floor, then drop them back.
    let first = ring["first_id"].as_u64().unwrap();
    let ids: Vec<u64> = (first..first + 8).collect();
    let snapped = c(
        agent,
        "entity_align",
        json!({ "ids": [ids[0]], "mode": { "Grid": { "cell": [4, 0, 0] } } }),
    );
    assert_eq!(snapped["first"][0]["to"][0], 8.0);
    let dropped = c(
        agent,
        "entity_align",
        json!({ "ids": ids, "mode": { "Ground": {} } }),
    );
    assert_eq!(dropped["moved"], 8);
    assert_eq!(dropped["unplaced_total"], 0);
    let one = c(
        agent,
        "scene_measure",
        json!({ "measure": { "Entity": { "id": first } } }),
    );
    // Resting on the floor (top at y 0).
    assert!((one["bounds"]["min"][1].as_f64().unwrap()).abs() < 1e-2, "{one}");

    // Nothing below: reported, not moved.
    let far = c(
        agent,
        "blockout_add",
        json!({ "kind": "Box", "position": [100, 5, 100], "size": [1, 1, 1] }),
    );
    let lost = c(
        agent,
        "entity_align",
        json!({ "ids": [far["first_id"]], "mode": { "Ground": {} } }),
    );
    assert_eq!(lost["unplaced_total"], 1);
    assert_eq!(lost["moved"], 0);

    // Spread three boxes evenly.
    let a = c(
        agent,
        "blockout_add",
        json!({ "kind": "Box", "position": [0, 0, -15], "size": [1, 1, 1] }),
    )["first_id"]
        .as_u64()
        .unwrap();
    for _ in 0..2 {
        c(
            agent,
            "entity_array",
            json!({ "id": a, "pattern": { "Line": { "offset": [0, 0, 0], "count": 1 } } }),
        );
    }
    c(
        agent,
        "entity_align",
        json!({ "ids": [a, a + 1, a + 2], "mode": { "Spread": { "from": [-6, 0.5, -15], "to": [6, 0.5, -15] } } }),
    );
    let mid = c(
        agent,
        "scene_measure",
        json!({ "measure": { "Entity": { "id": a + 1 } } }),
    );
    near(&mid["bounds"]["min"], &[-0.5, 0.0, -15.5]);

    // Measure: distance, near (paged).
    let d = c(
        agent,
        "scene_measure",
        json!({ "measure": { "Distance": { "a": a, "b": a + 2 } } }),
    );
    assert!((d["centre_distance"].as_f64().unwrap() - 12.0).abs() < 1e-2);
    assert!((d["gap"].as_f64().unwrap() - 11.0).abs() < 1e-2);
    let n = c(
        agent,
        "scene_measure",
        json!({ "measure": { "Near": { "point": [0, 0, 0], "radius": 7, "limit": 3 } } }),
    );
    assert_eq!(n["near"].as_array().unwrap().len(), 3);
    assert!(n["total"].as_u64().unwrap() > 3);
    let rest = c(
        agent,
        "scene_measure",
        json!({ "measure": { "Near": { "point": [0, 0, 0], "radius": 7, "offset": n["next_offset"], "limit": 50 } } }),
    );
    assert_eq!(
        rest["near"].as_array().unwrap().len() as u64 + 3,
        n["total"].as_u64().unwrap()
    );

    // A refused edit changes nothing, with a fix.
    let err = agent
        .call(
            "entity_array",
            with(
                &t,
                json!({ "id": floor_id + 9999, "pattern": { "Line": { "offset": [1, 0, 0], "count": 1 } } }),
            ),
        )
        .unwrap_err();
    assert!(err.to_string().contains("no entity"), "{err}");
    let err = agent
        .call(
            "blockout_add",
            with(
                &t,
                json!({ "kind": "Box", "position": [0, 0, 0], "size": [0, 1, 1] }),
            ),
        )
        .unwrap_err();
    assert!(err.to_string().contains("above 0"), "{err}");
}

#[test]
fn on_a_scene_file() {
    let mut agent = start("file");
    exercise(&mut agent, None);
    let v = call(&mut agent, "scene_validate", json!({ "scene": SCENE }));
    assert_eq!(v["canonical"], true, "{v}");
}

#[test]
fn on_a_live_session() {
    let mut agent = start("session");
    let s = call(&mut agent, "session_start", json!({ "scene": SCENE }));
    let id = s["session"].as_str().unwrap().to_string();
    exercise(&mut agent, Some(&id));
    call(&mut agent, "session_step", json!({ "session": id, "ticks": 3 }));
}

/// A ramp's slab is a physical box: a ray from above hits it at the height the slope has
/// there, and the wall/ramp/stairs data survive a run of the physics.
#[test]
fn ramp_surface_is_where_it_should_be() {
    let mut agent = start("ramp");
    call(
        &mut agent,
        "blockout_add",
        json!({ "scene": SCENE, "kind": "Ramp", "position": [0, 0, 0], "size": [2, 1, 4] }),
    );
    call(
        &mut agent,
        "resource_set",
        json!({ "scene": SCENE, "resource": "PhysicsSettings", "value": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } }),
    );
    let s = call(&mut agent, "session_start", json!({ "scene": SCENE }));
    let id = s["session"].as_str().unwrap().to_string();
    call(&mut agent, "session_step", json!({ "session": id, "ticks": 1 }));
    for (z, y) in [(-1.0, 0.25), (0.0, 0.5), (1.0, 0.75)] {
        let hit = call(
            &mut agent,
            "observe_raycast",
            json!({ "session": id, "origin": [0, 5, z], "direction": [0, -1, 0] }),
        );
        let got = hit["hit"]["point"][1].as_f64().unwrap();
        assert!((got - y).abs() < 1e-2, "z {z}: top is at {got}, want {y}");
    }
}

/// 200 entities in under 20 calls, each answer small.
#[test]
fn a_200_entity_level_in_under_20_calls() {
    let mut agent = start("level");
    let mut calls = 0;
    let mut go = |agent: &mut Agent, op: &str, v: Value| {
        calls += 1;
        call(agent, op, v)
    };
    go(
        &mut agent,
        "blockout_add",
        json!({ "scene": SCENE, "kind": "Box", "position": [0, -1, 0], "size": [80, 1, 80], "name": "floor" }),
    );
    let tile = go(
        &mut agent,
        "blockout_add",
        json!({ "scene": SCENE, "kind": "Box", "position": [0, 0, 0], "size": [1, 0.2, 1], "name": "tile" }),
    );
    let id = tile["first_id"].clone();
    go(
        &mut agent,
        "entity_array",
        json!({ "scene": SCENE, "id": id, "pattern": { "Grid": { "counts": [14, 1, 14], "spacing": [2, 0, 2] } } }),
    );
    let post = go(
        &mut agent,
        "blockout_add",
        json!({ "scene": SCENE, "kind": "Cylinder", "position": [-30, 0, -30], "size": [0.5, 3, 0.5], "name": "post" }),
    );
    go(
        &mut agent,
        "entity_array",
        json!({ "scene": SCENE, "id": post["first_id"], "pattern": { "Line": { "offset": [2, 0, 0], "count": 29 } } }),
    );
    for (i, z) in [-35.0, 35.0].iter().enumerate() {
        go(
            &mut agent,
            "blockout_add",
            json!({ "scene": SCENE, "kind": "Wall", "position": [-35, 0, z], "size": [1, 3, 0.3], "to": [35, z], "name": format!("wall{i}") }),
        );
    }
    go(
        &mut agent,
        "blockout_add",
        json!({ "scene": SCENE, "kind": "Stairs", "position": [30, 0, 0], "size": [4, 3, 8], "steps": 15 }),
    );
    let ids: Vec<u64> = (3..=197).collect();
    go(
        &mut agent,
        "entity_align",
        json!({ "scene": SCENE, "ids": ids, "mode": { "Ground": {} } }),
    );
    let all = go(
        &mut agent,
        "scene_measure",
        json!({ "scene": SCENE, "measure": "Scene" }),
    );
    go(&mut agent, "scene_validate", json!({ "scene": SCENE }));
    assert!(all["sized"].as_u64().unwrap() >= 200, "{all}");
    assert!(calls < 20, "{calls} calls");
}
