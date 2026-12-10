//! Package WLD-2 (decisions 0426, 0427): the track variant drives and repeats with its pinned
//! hashes and reference image, `mesh_sweep` makes the same mesh in a file, a session and a
//! `.glb`, its collider is hit by rays, `OnPath` moves entities once, round and back and
//! forth, and scripts read paths with `engine.pathAt`.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_swept_track_drives_and_repeats() {
    for test in [
        "examples/path-track.test.json",
        "examples/path-track-idle.test.json",
    ] {
        let mut hashes = Vec::new();
        for _ in 0..2 {
            let mut agent = Agent::new(root(), false);
            let out = agent.call("test_run", json!({ "path": test })).unwrap();
            assert_eq!(out["failed"], 0, "{out}");
            hashes.push(out["results"][0]["state_hash"].clone());
        }
        assert_eq!(hashes[0], hashes[1], "{test}");
    }
    // The walls are one swept mesh each, and their colliders stop rays where the boxes did.
    let mut agent = Agent::new(root(), false);
    let scene = "examples/path-track.scene.json";
    let outer = agent
        .call(
            "observe_raycast",
            json!({ "scene": scene, "ticks": 2, "origin": [10, 0.5, 14], "direction": [0, 0, 1], "max_distance": 20 }),
        )
        .unwrap();
    assert_eq!(outer["hit"]["entity"], 102, "{outer}");
    assert!((outer["hit"]["distance"].as_f64().unwrap() - 3.0).abs() < 1e-3);
    let inner = agent
        .call(
            "observe_raycast",
            json!({ "scene": scene, "ticks": 2, "origin": [28, 0.3, 3], "direction": [-1, 0, 0], "max_distance": 20 }),
        )
        .unwrap();
    assert_eq!(inner["hit"]["entity"], 103, "{inner}");
    let summary = agent
        .call("scene_find", json!({ "scene": scene, "name": "*wall" }))
        .unwrap();
    assert_eq!(summary["total"], 2, "{summary}");
}

fn place(x: f32, y: f32, z: f32) -> Value {
    json!({ "translation": { "x": x, "y": y, "z": z },
        "rotation": { "x": 0, "y": 0, "z": 0, "w": 1 }, "scale": { "x": 1, "y": 1, "z": 1 } })
}

fn temp(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("sproutyard-path-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn mesh_sweep_makes_the_same_mesh_in_files_sessions_and_glb() {
    let dir = temp("ops");
    let mut agent = Agent::new(&dir, false);
    let scene = "road.scene.json";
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
    let points: Vec<Value> = [[0, 0], [20, 0], [40, 10], [60, 0]]
        .iter()
        .map(|p| json!({ "x": p[0], "y": 0, "z": p[1] }))
        .collect();
    agent
        .call(
            "entity_create",
            json!({ "scene": scene, "id": 1, "name": "road", "components": {
                "Transform": place(0.0, 0.0, 0.0),
                "Path": { "points": points, "closed": false, "kind": "Smooth" } } }),
        )
        .unwrap();
    let road = json!({ "scene": scene, "entity": 1, "outline": [[-3, 0], [3, 0]], "banks": [0, 0, 10, 0],
        "step": 2, "uv_length": 6, "mesh": "road", "collider": true });
    let made = agent.call("mesh_sweep", road.clone()).unwrap();
    assert_eq!(made["asset"], "mesh:road");
    assert!(made["triangles"].as_u64().unwrap() > 60, "{made}");
    let text = std::fs::read_to_string(dir.join(scene)).unwrap();
    for part in ["\"PathSweep\"", "\"mesh:road\"", "\"TriMesh\""] {
        assert!(text.contains(part), "{part} is in the file");
    }
    // A car dropped on the road lands on the swept collider.
    let hit = agent
        .call(
            "observe_raycast",
            json!({ "scene": scene, "ticks": 1, "origin": [20, 5, 0.5], "direction": [0, -1, 0] }),
        )
        .unwrap();
    assert_eq!(hit["hit"]["entity"], 1, "{hit}");
    // The same sweep of a live session reports the same mesh.
    let session = agent.call("session_start", json!({ "scene": scene })).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let mut live = road.clone();
    live["scene"] = Value::Null;
    live["session"] = json!(session);
    let again = agent.call("mesh_sweep", live).unwrap();
    assert_eq!(again["vertices"], made["vertices"]);
    assert_eq!(again["bounds"], made["bounds"]);
    // Points along it, bounded.
    let s = agent
        .call("path_sample", json!({ "scene": scene, "entity": 1, "count": 5 }))
        .unwrap();
    assert_eq!(s["kind"], "Smooth");
    assert_eq!(s["points"].as_array().unwrap().len(), 5);
    assert_eq!(s["points"][4]["position"], json!([60.0, 0.0, 0.0]));
    assert!((s["length"].as_f64().unwrap() - made["length"].as_f64().unwrap()).abs() < 1e-9);
    let err = agent
        .call("path_sample", json!({ "scene": scene, "entity": 1, "count": 65 }))
        .unwrap_err();
    assert!(format!("{err:?}").contains("at most 64"));
    // As a file beside the scene: the model and the collider name the .glb.
    let mut file = road.clone();
    file["glb"] = json!("road.glb");
    let glb = agent.call("mesh_sweep", file).unwrap();
    assert_eq!(glb["asset"], "road.glb");
    assert_eq!(glb["vertices"], made["vertices"]);
    let bytes = std::fs::read(dir.join("road.glb")).unwrap();
    assert_eq!(&bytes[0..4], b"glTF");
    let text = std::fs::read_to_string(dir.join(scene)).unwrap();
    assert!(!text.contains("\"PathSweep\""), "the file replaces the recipe");
    let hit = agent
        .call(
            "observe_raycast",
            json!({ "scene": scene, "ticks": 1, "origin": [20, 5, 0.5], "direction": [0, -1, 0] }),
        )
        .unwrap();
    assert_eq!(
        hit["hit"]["entity"], 1,
        "the collider is built from the .glb: {hit}"
    );
    // Bad recipes say what is wrong.
    let mut bad = road.clone();
    bad["banks"] = json!([0, 1]);
    let err = agent.call("mesh_sweep", bad).unwrap_err();
    assert!(format!("{err:?}").contains("one per path point"), "{err:?}");
    std::fs::remove_dir_all(&dir).ok();
}

const READER: &str = r#"
export function update(self: Entity): void {
  const p = engine.pathAt(1, 15);
  if (p) {
    self.state.x = p.x;
    self.state.z = p.z;
    self.state.length = p.length;
  }
}
"#;

#[test]
fn riders_go_once_round_and_back_and_scripts_read_paths() {
    let dir = temp("riders");
    std::fs::write(dir.join("reader.ts"), READER).unwrap();
    let mut agent = Agent::new(&dir, false);
    let scene = "riders.scene.json";
    agent
        .call("scene_create", json!({ "scene": scene, "template": "empty" }))
        .unwrap();
    // A straight path 10 + 10 m long, turned 90 degrees round Y and lifted: riders follow the
    // entity's placement.
    let turned = json!({ "translation": { "x": 0, "y": 2, "z": 0 },
        "rotation": { "x": 0, "y": 0.70710677, "z": 0, "w": 0.70710677 }, "scale": { "x": 1, "y": 1, "z": 1 } });
    agent
        .call(
            "entity_create",
            json!({ "scene": scene, "id": 1, "components": { "Transform": turned,
                "Path": { "points": [{ "x": 0, "y": 0, "z": 0 }, { "x": 10, "y": 0, "z": 0 }, { "x": 10, "y": 0, "z": 10 }],
                    "closed": false, "kind": "Straight" } } }),
        )
        .unwrap();
    for (id, mode, speed, face) in [
        (2, "Once", 4.0, true),
        (3, "Loop", 4.0, false),
        (4, "BackAndForth", 4.0, false),
    ] {
        agent
            .call(
                "entity_create",
                json!({ "scene": scene, "id": id, "components": { "Transform": place(0.0, 0.0, 0.0),
                    "OnPath": { "path": 1, "distance": 0, "speed": speed, "mode": mode, "face": face } } }),
            )
            .unwrap();
    }
    agent
        .call(
            "entity_create",
            json!({ "scene": scene, "id": 5, "components": { "Script": { "path": "reader.ts" } } }),
        )
        .unwrap();
    // 6 s at 60 ticks: 24 m of a 20 m path.
    let mut assertions = vec![
        json!({ "event": { "kind": "path_end", "at_least": 1, "at_most": 1 } }),
        json!({ "event": { "kind": "script_error", "at_most": 0 } }),
        json!({ "field": { "entity": 2, "path": "OnPath.distance", "op": "eq", "value": 20.0 } }),
        json!({ "field": { "entity": 4, "path": "OnPath.speed", "op": "eq", "value": -4.0 } }),
        json!({ "field": { "entity": 5, "path": "ScriptState.data.length", "op": "eq", "value": 20.0 } }),
    ];
    let near = [
        (3, "OnPath.distance", 4.0),
        (4, "OnPath.distance", 16.0),
        // The path's end (10, 0, 10) turned 90 degrees round Y is (10, 2, -10).
        (2, "Transform.translation.x", 10.0),
        (2, "Transform.translation.y", 2.0),
        (2, "Transform.translation.z", -10.0),
        // Facing along the last leg (world +X): -Z turned a quarter round Y the other way.
        (2, "Transform.rotation.y", -std::f64::consts::FRAC_1_SQRT_2),
        (2, "Transform.rotation.w", std::f64::consts::FRAC_1_SQRT_2),
        // 15 m along: 5 m into the second leg, (10, 0, 5) turned is (5, 2, -10).
        (5, "ScriptState.data.x", 5.0),
        (5, "ScriptState.data.z", -10.0),
    ];
    for (entity, path, value) in near {
        for (op, v) in [("gt", value - 0.01), ("lt", value + 0.01)] {
            assertions.push(json!({ "field": { "entity": entity, "path": path, "op": op, "value": v } }));
        }
    }
    let scenario = json!({ "scene": scene, "seed": 1, "ticks": 360, "assertions": assertions });
    let out = agent.call("test_run", json!({ "scenario": scenario })).unwrap();
    assert_eq!(out["failed"], 0, "{out}");
    // Runs and restores repeat: the riders' distances are scene state.
    let a = agent.call("test_run", json!({ "scenario": scenario })).unwrap();
    assert_eq!(a["results"][0]["state_hash"], out["results"][0]["state_hash"]);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn a_bad_path_is_refused_with_its_entity() {
    let dir = temp("bad");
    let mut agent = Agent::new(&dir, false);
    let scene = "bad.scene.json";
    agent
        .call("scene_create", json!({ "scene": scene, "template": "empty" }))
        .unwrap();
    agent
        .call(
            "entity_create",
            json!({ "scene": scene, "id": 7, "components": {
                "Path": { "points": [{ "x": 0, "y": 0, "z": 0 }, { "x": 1, "y": 0, "z": 0 }, { "x": 2, "y": 0, "z": 0 }],
                    "closed": false, "kind": "Handles" } } }),
        )
        .unwrap();
    let err = agent
        .call("session_start", json!({ "scene": scene }))
        .unwrap_err();
    let text = format!("{err:?}");
    assert!(text.contains("path.path") && text.contains("4, 7, 10"), "{text}");
    std::fs::remove_dir_all(&dir).ok();
}
