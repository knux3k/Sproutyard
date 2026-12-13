//! Package WLD-7 (decisions 0436, 0437): the 64 x 64 x 4 grid map dungeon repeats with its
//! pinned state hash and reference image, and the grid map operations edit and read a scene
//! file and a live session, where an edit rebuilds only the touched chunk.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::Path;

#[test]
fn the_grid_dungeon_repeats() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(&root, false);
        let out = agent
            .call("test_run", json!({ "path": "examples/grid-dungeon.test.json" }))
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

fn map(layers: &[&[&str]]) -> Value {
    let kind = |s: &str, solid: bool| {
        json!({ "symbol": s, "model": "primitive:cube", "prefab": "", "turn": 0, "solid": solid,
            "block": solid, "offset": { "x": 0, "y": 0, "z": 0 }, "scale": { "x": 1, "y": 1, "z": 1 },
            "color": { "r": 1, "g": 1, "b": 1, "a": 1 } })
    };
    json!({
        "cell_size": { "x": 1, "y": 1, "z": 1 },
        "palette": [kind("#", true), kind("t", false)],
        "layers": layers.iter().map(|rows| json!({ "rows": rows })).collect::<Vec<_>>()
    })
}

#[test]
fn operations_edit_and_read_files_and_sessions() {
    let dir = std::env::temp_dir().join(format!("sproutyard-gridmap-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut agent = Agent::new(&dir, false);
    let scene = "level.scene.json";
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
    let row = ".".repeat(40);
    let floor = vec![row.as_str(); 20];
    agent
        .call(
            "entity_create",
            json!({ "scene": scene, "id": 5, "components": { "GridMap": map(&[&floor, &floor]) } }),
        )
        .unwrap();
    let out = agent
        .call(
            "gridmap_fill",
            json!({ "scene": scene, "entity": 5, "width": 40, "depth": 20, "symbol": "#" }),
        )
        .unwrap();
    assert_eq!(out["changed"], 800, "{out}");
    let out = agent
        .call(
            "gridmap_fill",
            json!({ "scene": scene, "entity": 5, "x": 2, "z": 2, "width": 3, "depth": 1, "layers": 2, "symbol": "t" }),
        )
        .unwrap();
    assert_eq!(out["changed"], 6, "{out}");
    let out = agent
        .call(
            "gridmap_set",
            json!({ "scene": scene, "entity": 5, "layer": 1, "x": 10, "z": 0, "rows": ["##", "#"] }),
        )
        .unwrap();
    assert_eq!(out["changed"], 3, "{out}");
    let err = agent
        .call(
            "gridmap_set",
            json!({ "scene": scene, "entity": 5, "layer": 1, "x": 39, "z": 0, "rows": ["##"] }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("outside the 40 x 20 map"), "{err}");
    let err = agent
        .call(
            "gridmap_fill",
            json!({ "scene": scene, "entity": 5, "layer": 1, "width": 1, "depth": 1, "layers": 2, "symbol": "#" }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("no layer 2"), "{err}");

    let out = agent
        .call(
            "gridmap_get",
            json!({ "scene": scene, "entity": 5, "layer": 1, "count": 2, "width": 12 }),
        )
        .unwrap();
    assert_eq!(out["rows"], json!(["..........##", "..........#."]), "{out}");
    assert_eq!(
        (out["width"].clone(), out["depth"].clone()),
        (json!(40), json!(20))
    );
    assert_eq!(
        (out["symbols"].as_str(), out["solid"].as_str()),
        (Some("#t"), Some("#"))
    );
    assert_eq!(out["next_z"], 2);
    assert!(out["boxes"].as_u64().unwrap() > 0, "{out}");
    assert!(out.to_string().len() < 2048);

    // A session: the edit is made in place, rebuilds one chunk and collides at once.
    let sid = agent.call("session_start", json!({ "scene": scene })).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let before = agent
        .call("gridmap_get", json!({ "session": sid, "entity": 5, "count": 1 }))
        .unwrap();
    let out = agent
        .call(
            "gridmap_set",
            json!({ "session": sid, "entity": 5, "layer": 1, "x": 20, "z": 10, "rows": ["#"] }),
        )
        .unwrap();
    assert_eq!(out["changed"], 1, "{out}");
    let after = agent
        .call(
            "gridmap_get",
            json!({ "session": sid, "entity": 5, "layer": 1, "z": 10, "count": 1 }),
        )
        .unwrap();
    assert_eq!(&after["rows"][0].as_str().unwrap()[20..21], "#");
    assert!(
        after["boxes"].as_u64() > before["boxes"].as_u64(),
        "{before} {after}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
