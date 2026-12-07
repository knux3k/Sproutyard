//! Package WLD-3 (decisions 0428 to 0430): the sculpted terrain example repeats with its pinned
//! state hash and reference image, and the terrain operations make, edit and sample a scene
//! file and a live session with the same bytes.

use engine_agent::Agent;
use serde_json::json;
use std::path::Path;

#[test]
fn the_sculpted_valley_repeats() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(&root, false);
        let out = agent
            .call("test_run", json!({ "path": "examples/terrain-valley.test.json" }))
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

#[test]
fn operations_make_edit_and_sample_files_and_sessions() {
    let dir = std::env::temp_dir().join(format!("sproutyard-terrain-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut agent = Agent::new(&dir, false);
    let scene = "land.scene.json";
    agent
        .call("scene_create", json!({ "scene": scene, "template": "empty" }))
        .unwrap();
    agent
        .call(
            "resource_set",
            json!({ "scene": scene, "resource": "PhysicsSettings",
                "value": { "mode": "Dim3", "gravity": { "x": 0, "y": -9.81, "z": 0 } } }),
        )
        .unwrap();
    let made = agent
        .call(
            "terrain_create",
            json!({ "scene": scene, "name": "land", "position": [-50, 0, -50], "columns": 100, "rows": 100,
                "step_mm": 10, "noise": { "wavelength_m": 30, "amplitude_m": 5, "seed": 3 },
                "layers": [{ "color": [0.3, 0.5, 0.2], "numbers": [7] }, { "color": [0.5, 0.5, 0.5] }] }),
        )
        .unwrap();
    let id = made["entity"].as_u64().unwrap();
    assert_eq!(made["size_m"], json!([100.0, 100.0]));
    let strokes = json!([
        { "mode": "raise", "x": 0, "z": 0, "radius": 8, "amount": 200 },
        { "mode": "paint", "x": 0, "z": 0, "radius": 6, "amount": 255, "layer": 1 },
        { "mode": "smooth", "x": 3, "z": 0, "radius": 5, "amount": 50 }
    ]);
    let edited = agent
        .call(
            "terrain_edit",
            json!({ "scene": scene, "entity": id, "strokes": strokes }),
        )
        .unwrap();
    assert!(edited["changed"].as_u64().unwrap() > 100, "{edited}");
    assert!(edited["edited_blocks"].as_u64().unwrap() >= 1);
    let text = std::fs::read_to_string(dir.join(scene)).unwrap();
    assert!(text.contains("\"edits\": [\n"), "the edits are in the file");
    let sample = agent
        .call(
            "terrain_sample",
            json!({ "scene": scene, "entity": id, "points": [[0, 0], [40, 40], [80, 0]] }),
        )
        .unwrap();
    assert_eq!(sample["chunks"], 4);
    assert_eq!(sample["samples"][0]["weights"], json!([0, 255, 0, 0]));
    assert!(sample["samples"][2]["height"].is_null());
    let h0 = sample["samples"][0]["height"].as_f64().unwrap();
    // A session gets the same strokes in place and ends with the same ground.
    let session = agent.call("session_start", json!({ "scene": scene })).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let undo = json!([{ "mode": "lower", "x": 0, "z": 0, "radius": 8, "amount": 200 }]);
    agent
        .call(
            "terrain_edit",
            json!({ "session": session, "entity": id, "strokes": undo }),
        )
        .unwrap();
    let live = agent
        .call(
            "terrain_sample",
            json!({ "session": session, "entity": id, "points": [[0, 0]] }),
        )
        .unwrap();
    let h1 = live["samples"][0]["height"].as_f64().unwrap();
    assert!((h0 - h1 - 2.0).abs() < 0.02, "{h0} {h1}");
    assert_eq!(live["bodies"], 4);
    // Bad strokes are refused with the stroke's number.
    let err = agent
        .call(
            "terrain_edit",
            json!({ "scene": scene, "entity": id, "strokes": [{ "mode": "paint", "x": 0, "z": 0, "radius": 2, "amount": 0 }] }),
        )
        .unwrap_err();
    assert!(format!("{err:?}").contains("stroke 0"), "{err:?}");
    std::fs::remove_dir_all(&dir).ok();
}
