//! Wind and blasts through the operation table and a script (PHY-7, decision 0479): the
//! example scene runs the same twice, `physics_blast` pushes a body in a live session, and a
//! script's `engine.blast` does the same as the operation.
#![cfg(feature = "script")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

fn start(agent: &mut Agent) -> String {
    let s = call(
        agent,
        "session_start",
        json!({ "scene": "wind.scene.json", "seed": 1 }),
    );
    s["session"].as_str().unwrap().to_string()
}

fn velocity(agent: &mut Agent, id: &str, entity: u64) -> [f64; 3] {
    let e = call(agent, "observe_entity", json!({ "session": id, "id": entity }));
    let v = &e["components"]["Velocity"];
    [
        v["x"].as_f64().unwrap(),
        v["y"].as_f64().unwrap(),
        v["z"].as_f64().unwrap(),
    ]
}

#[test]
fn the_wind_example_runs_the_same_twice_and_the_wind_moves_its_boxes() {
    let hash = |agent: &mut Agent| {
        let id = start(agent);
        call(agent, "session_step", json!({ "session": id, "ticks": 300 }));
        let h = call(agent, "observe_stats", json!({ "session": id }));
        (h["state_hash"].clone(), velocity(agent, &id, 4))
    };
    let mut a = Agent::new(examples(), false);
    let (h1, v1) = hash(&mut a);
    let (h2, v2) = hash(&mut a);
    assert_eq!(h1, h2, "two runs of the wind example differ");
    assert_eq!(v1, v2);
    // Box 4 (entity id 4) is the lightest of the row of cubes: the 7 m/s wind (mostly +x)
    // blows it along.
    assert!(v1[0] > 0.1, "the light box did not move with the wind: {v1:?}");
}

#[test]
fn physics_blast_pushes_a_body_away_in_the_next_step_and_checks_its_numbers() {
    let mut a = Agent::new(examples(), false);
    let id = start(&mut a);
    call(&mut a, "session_step", json!({ "session": id, "ticks": 2 }));
    let before = velocity(&mut a, &id, 4);
    // Box 4 sits at x -8, y 0.5, z -3: blast from two metres to its left, so it goes +x.
    let waiting = call(
        &mut a,
        "physics_blast",
        json!({ "session": id, "at": [-10.0, 0.5, -3.0], "radius": 5.0, "impulse": 100.0 }),
    );
    assert_eq!(waiting["waiting"], 1);
    call(&mut a, "session_step", json!({ "session": id, "ticks": 1 }));
    let after = velocity(&mut a, &id, 4);
    // 60 N s at a 2 kg-ish cube is far above the wind's own push.
    assert!(after[0] - before[0] > 5.0, "{before:?} then {after:?}");
    let bad = a.call(
        "physics_blast",
        json!({ "session": id, "at": [0.0, 0.0, 0.0], "radius": 0.0, "impulse": 1.0 }),
    );
    assert!(bad.is_err(), "a radius of 0 is refused");
    let bad = a.call(
        "physics_blast",
        json!({ "session": id, "at": [0.0, 0.0, 0.0], "radius": 1.0, "impulse": 1.0, "falloff": "wide" }),
    );
    assert!(bad.is_err(), "an unknown falloff is refused");
}

#[test]
fn a_script_blast_goes_through_the_same_list() {
    let mut a = Agent::new(examples(), false);
    let id = start(&mut a);
    // The example's blaster fires every four seconds (240 ticks), at its own spot, radius 6.
    call(&mut a, "session_step", json!({ "session": id, "ticks": 239 }));
    let before = velocity(&mut a, &id, 7);
    call(&mut a, "session_step", json!({ "session": id, "ticks": 3 }));
    let after = velocity(&mut a, &id, 7);
    let jump =
        ((after[0] - before[0]).powi(2) + (after[1] - before[1]).powi(2) + (after[2] - before[2]).powi(2))
            .sqrt();
    assert!(
        jump > 1.0,
        "the blast did not move box 7: {before:?} then {after:?}"
    );
}
