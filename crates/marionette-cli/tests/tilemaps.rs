//! Package TWO-1 (decisions 0440, 0441): the tile-map variant of the top-down proof game wins
//! with the same scripted input (state hash and reference image pinned in its scenario), and
//! the tile map operations edit and read a scene file and a live session.

use marionette_agent::Agent;
use serde_json::{Value, json};
use std::path::Path;

#[test]
fn the_tile_map_variant_wins_and_repeats() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(&root, false);
        let out = agent
            .call("test_run", json!({ "path": "examples/tile-keeper.test.json" }))
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

fn map(rows: &[&str]) -> Value {
    json!({
        "tileset": "builtin:atlas",
        "tile_size": { "width": 32, "height": 32 },
        "cell_size": { "x": 1, "y": 1 },
        "depth": 0,
        "color": { "r": 1, "g": 1, "b": 1, "a": 1 },
        "palette": [{ "symbol": "#", "tile": 4, "solid": true, "one_way": false, "flip_x": false, "flip_y": false }],
        "layers": [{ "rows": rows, "layer": 0 }]
    })
}

#[test]
fn operations_edit_and_read_files_and_sessions() {
    let dir = std::env::temp_dir().join(format!("marionette-tilemap-ops-{}", std::process::id()));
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
                "value": { "mode": "Dim2", "gravity": { "x": 0, "y": -9.81, "z": 0 } } }),
        )
        .unwrap();
    agent
        .call(
            "entity_create",
            json!({ "scene": scene, "id": 5, "components": { "TileMap": map(&["......", "......", "......"]) } }),
        )
        .unwrap();
    let out = agent
        .call(
            "tilemap_fill",
            json!({ "scene": scene, "entity": 5, "y": 2, "width": 6, "height": 1, "symbol": "#" }),
        )
        .unwrap();
    assert_eq!(out["changed"], 6, "{out}");
    let out = agent
        .call(
            "tilemap_set",
            json!({ "scene": scene, "entity": 5, "x": 1, "y": 0, "rows": ["#", "##"] }),
        )
        .unwrap();
    assert_eq!(out["changed"], 3, "{out}");
    let err = agent
        .call(
            "tilemap_set",
            json!({ "scene": scene, "entity": 5, "x": 5, "y": 0, "rows": ["##"] }),
        )
        .unwrap_err();
    assert!(err.to_string().contains("outside the 6 x 3 map"), "{err}");

    let out = agent
        .call("tilemap_get", json!({ "scene": scene, "entity": 5 }))
        .unwrap();
    assert_eq!(out["rows"], json!([".#....", ".##...", "######"]), "{out}");
    assert_eq!(
        (out["width"].clone(), out["solid"].clone()),
        (json!(6), json!("#"))
    );
    // Built by the module: one chunk, three boxes (two single cells merge down: x 1 rows 0-2
    // is one run; the rest of the floor and the cell at 2,1 make the others).
    assert_eq!(out["chunks"], 1, "{out}");
    let boxes = out["boxes"].as_u64().unwrap();
    assert!((2..=4).contains(&boxes), "{out}");
    let page = agent
        .call(
            "tilemap_get",
            json!({ "scene": scene, "entity": 5, "y": 1, "count": 1, "x": 2, "width": 3 }),
        )
        .unwrap();
    assert_eq!(
        (page["rows"].clone(), page["next_y"].clone()),
        (json!(["#.."]), json!(2))
    );

    // A live session is edited in place.
    let s = agent.call("session_start", json!({ "scene": scene })).unwrap();
    let id = s["session"].as_str().unwrap().to_string();
    agent
        .call(
            "tilemap_fill",
            json!({ "session": id, "entity": 5, "width": 6, "height": 3, "symbol": "." }),
        )
        .unwrap();
    let out = agent
        .call("tilemap_get", json!({ "session": id, "entity": 5 }))
        .unwrap();
    assert_eq!(out["rows"], json!(["......", "......", "......"]), "{out}");
    assert_eq!(
        (out["chunks"].clone(), out["boxes"].clone()),
        (json!(0), json!(0)),
        "{out}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}
