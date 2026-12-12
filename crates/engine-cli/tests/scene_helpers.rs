//! Package TWO-4 (decision 0446): parallax layers change nothing a tick computes, the
//! tile-editor import writes a level that runs, and script queries stop at solid tiles and
//! name the map and cell.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::Path;

fn root() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent.call(op, input).unwrap_or_else(|e| panic!("{op}: {e}"))
}

#[test]
fn the_scenarios_pass_and_repeat() {
    for path in [
        "examples/scroll-layers.test.json",
        "examples/scroll-layers-far.test.json",
        "examples/tile-ray.test.json",
    ] {
        let mut hashes = Vec::new();
        for _ in 0..2 {
            let mut agent = Agent::new(root(), false);
            let out = agent.call("test_run", json!({ "path": path })).unwrap();
            assert_eq!(out["failed"], 0, "{path}: {out}");
            hashes.push(out["results"][0]["state_hash"].clone());
        }
        assert_eq!(hashes[0], hashes[1], "{path}");
    }
}

/// Parallax is read by the renderer only: removing every `Parallax` component before or
/// after the run leaves the same state hash, so no system reads it and the camera's place
/// moves nothing in the world.
#[test]
fn parallax_changes_nothing_a_tick_computes() {
    let scene = "examples/scroll-layers.scene.json";
    let text = std::fs::read_to_string(root().join(scene)).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    let ids: Vec<u64> = file["entities"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["components"].get("Parallax").is_some())
        .filter_map(|e| e["id"].as_u64())
        .collect();
    assert_eq!(ids.len(), 4, "three clouds and the hills");
    let mut agent = Agent::new(root(), false);
    let strip = |agent: &mut Agent, session: &str| {
        for id in &ids {
            call(
                agent,
                "component_remove",
                json!({ "session": session, "id": id, "component": "Parallax" }),
            );
        }
    };
    // Without the component from the first tick.
    let s = call(&mut agent, "session_start", json!({ "scene": scene, "seed": 1 }));
    let without = s["session"].as_str().unwrap().to_string();
    strip(&mut agent, &without);
    let a = call(
        &mut agent,
        "session_step",
        json!({ "session": without, "ticks": 30 }),
    );
    // With it for 29 ticks, removed for the last one.
    let s = call(
        &mut agent,
        "session_start",
        json!({ "scene": scene, "seed": 1, "ticks": 29 }),
    );
    let with = s["session"].as_str().unwrap().to_string();
    strip(&mut agent, &with);
    let b = call(&mut agent, "session_step", json!({ "session": with, "ticks": 1 }));
    assert_eq!(a["state_hash"], b["state_hash"], "{a} {b}");
}

const MAP: &str = "examples/tiled-level.map.json";

fn project() -> (std::path::PathBuf, Agent) {
    let dir = std::env::temp_dir().join(format!("sproutyard-tilemap-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("maps")).unwrap();
    std::fs::copy(root().join(MAP), dir.join("maps/level.tmj")).unwrap();
    // The map names its tileset image as `tiles-16.png`; scenes in the project's root find it.
    std::fs::copy(
        root().join("examples/assets/tiles-16.png"),
        dir.join("tiles-16.png"),
    )
    .unwrap();
    let agent = Agent::new(&dir, false);
    (dir, agent)
}

#[test]
fn an_import_writes_entities_into_a_file_or_a_session_or_answers() {
    let (dir, mut agent) = project();
    // No target: the entities come back, nothing is written.
    let out = call(&mut agent, "tilemap_import", json!({ "file": "maps/level.tmj" }));
    assert_eq!(
        (
            out["width"].clone(),
            out["height"].clone(),
            out["layers"].clone(),
            out["objects"].clone()
        ),
        (json!(12), json!(6), json!(1), json!(2)),
        "{out}"
    );
    assert!(out["created"].as_array().unwrap().is_empty());
    // A scene file: the map, then one entity per object, named as in the editor.
    call(&mut agent, "scene_create", json!({ "scene": "level.scene.json" }));
    let out = call(
        &mut agent,
        "tilemap_import",
        json!({ "file": "maps/level.tmj", "scene": "level.scene.json", "name": "world",
                "cell": [2.0, 2.0], "at": [10.0, 0.0, 0.0] }),
    );
    assert_eq!(out["created"], json!([1, 2, 3]), "{out}");
    let scene: Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("level.scene.json")).unwrap()).unwrap();
    let names: Vec<&str> = scene["entities"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["world", "shooter", "flag"]);
    let shooter = &scene["entities"][1]["components"];
    // Pixel (24, 56) of 16-pixel tiles is cell (1.5, 3.5): two units a cell, from x = 10.
    assert_eq!(shooter["Transform"]["translation"]["x"], 13.0);
    assert_eq!(shooter["Transform"]["translation"]["y"], -7.0);
    assert_eq!(shooter["TileObject"]["class"], "spawn");
    let level = &scene["entities"][0]["components"];
    assert_eq!(level["TileMap"]["cell_size"]["x"], 2.0);
    assert_eq!(
        level["TileRules"]["animations"][0]["ticks"], 18,
        "300 ms is 18 ticks at 60 a second"
    );
    let read = call(
        &mut agent,
        "tilemap_get",
        json!({ "scene": "level.scene.json", "entity": 1, "y": 4, "count": 1 }),
    );
    assert_eq!(read["rows"][0], "############", "{read}");
    // A live session.
    call(&mut agent, "scene_create", json!({ "scene": "empty.scene.json" }));
    let s = call(
        &mut agent,
        "session_start",
        json!({ "scene": "empty.scene.json", "seed": 1 }),
    );
    let id = s["session"].as_str().unwrap().to_string();
    let out = call(
        &mut agent,
        "tilemap_import",
        json!({ "file": "maps/level.tmj", "session": id }),
    );
    assert_eq!(out["created"].as_array().unwrap().len(), 3, "{out}");
}

#[test]
fn what_cannot_be_imported_is_refused_with_the_editor_setting_to_change() {
    let (dir, mut agent) = project();
    let text = std::fs::read_to_string(dir.join("maps/level.tmj")).unwrap();
    std::fs::write(
        dir.join("maps/inf.tmj"),
        text.replace("\"infinite\": false", "\"infinite\": true"),
    )
    .unwrap();
    let err = agent
        .call("tilemap_import", json!({ "file": "maps/inf.tmj" }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("Infinite"), "{err}");
    let err = agent
        .call("tilemap_import", json!({ "file": "maps/missing.tmj" }))
        .unwrap_err()
        .to_string();
    assert!(err.contains("cannot read"), "{err}");
}
