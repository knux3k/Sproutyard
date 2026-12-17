//! Package WLD-15 (decisions 0605 and 0606) with the whole engine: the round world example
//! repeats with its pinned state hash and reference image, and the operations that take a
//! place on the ground take a face and report per face.

use engine_agent::Agent;
use serde_json::json;
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_round_world_walk_repeats() {
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(repo(), false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": "examples/round-world/world.test.json" }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

/// The whole planet at view scale 1 from 260 m and at view scale 10,000 from 3 km (near
/// plane 2 km): both match their references (decision 0447).
#[test]
fn the_whole_planet_at_two_view_scales() {
    let mut agent = Agent::new(repo(), false);
    for path in [
        "examples/round-world/whole.test.json",
        "examples/round-world/whole-far.test.json",
    ] {
        let out = agent.call("test_run", json!({ "path": path })).unwrap();
        assert_eq!(out["failed"], 0, "{path}: {out}");
    }
}

/// Water on the planet (WLD-20, decision 0653): a lake drawn from near, the whole planet's
/// lakes from far, and water crossing a face edge, each matching its reference.
#[test]
fn water_draws_on_the_planet() {
    let mut agent = Agent::new(repo(), false);
    for path in [
        "examples/round-world/water-near.test.json",
        "examples/round-world/water-far.test.json",
        "examples/round-world/water-edge.test.json",
    ] {
        let out = agent.call("test_run", json!({ "path": path })).unwrap();
        assert_eq!(out["failed"], 0, "{path}: {out}");
    }
}

#[test]
fn operations_take_a_face() {
    let dir = std::env::temp_dir().join(format!("sproutyard-round-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let scene = dir.join("world.scene.json");
    std::fs::copy(repo().join("examples/round-world/world.scene.json"), &scene).unwrap();
    let mut agent = Agent::new(&dir, false);
    let s = "world.scene.json";
    // The example's hole was dug on face 2 across its edge with face 0: both faces hold it.
    let sample = agent
        .call(
            "terrain_sample",
            json!({ "scene": s, "entity": 1, "face": 2, "points": [[127.0, 40.0], [64.0, 64.0]] }),
        )
        .unwrap();
    let hole = sample["samples"][0]["height"].as_f64().unwrap();
    let flat = sample["samples"][1]["height"].as_f64().unwrap();
    assert!(hole < flat, "{sample}");
    // A stroke on face 3 (the far side) by face metres.
    let edited = agent
        .call(
            "terrain_edit",
            json!({ "scene": s, "entity": 1, "strokes": [
                { "mode": "raise", "x": 30.0, "z": 30.0, "radius": 3.0, "amount": 200, "face": 3 }
            ] }),
        )
        .unwrap();
    assert!(edited["changed"].as_u64().unwrap() > 10, "{edited}");
    let bad = agent.call(
        "terrain_edit",
        json!({ "scene": s, "entity": 1, "strokes": [
            { "mode": "raise", "x": 1.0, "z": 1.0, "radius": 1.0, "amount": 1, "face": 6 }
        ] }),
    );
    assert!(bad.is_err());
    let info = agent
        .call(
            "terrain_tiles_info",
            json!({ "scene": s, "entity": 1, "ticks": 60 }),
        )
        .unwrap();
    let per_face = info["loaded_per_face"].as_array().unwrap();
    assert_eq!(per_face.len(), 6, "{info}");
    assert!(per_face[0].as_u64().unwrap() > 0, "{info}");
    let cells = agent
        .call(
            "world_cells_info",
            json!({ "scene": s, "ticks": 60, "face": 0, "x": 2, "z": 2 }),
        )
        .unwrap();
    assert_eq!(cells["live_per_face"].as_array().unwrap().len(), 6, "{cells}");
    assert_eq!(cells["cell"], "live", "{cells}");
}
