//! Package WLD-9 (decisions 0375 and 0376) with the whole engine: the tiled terrain example
//! repeats with its pinned state hash and reference image, gives the same hash on one job
//! thread and on four, and the tiled terrain operations make, edit, sample and read a scene
//! file and a live session.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_digging_rover_repeats() {
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(repo(), false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": "examples/terrain-tiles/world.test.json" }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

/// Tiles are built on the job pool in any order; the thread count never changes the result
/// (the pool is fixed when a process starts, so each count is its own run of the binary).
#[test]
fn one_and_four_job_threads_give_the_same_hash() {
    let hash = |threads: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
            .args([
                "run",
                "examples/terrain-tiles/world.scene.json",
                "--headless",
                "--ticks",
                "900",
                "--seed",
                "1",
                "--json",
            ])
            .current_dir(repo())
            .env("SPROUTYARD_JOB_THREADS", threads)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let v: Value = serde_json::from_slice(&out.stdout).unwrap();
        v["state_hash"].as_str().unwrap().to_string()
    };
    assert_eq!(hash("1"), hash("4"));
}

#[test]
fn operations_make_edit_sample_and_read_tiles() {
    let dir = std::env::temp_dir().join(format!("sproutyard-tiles-ops-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // A 4 x 2 tile world cut from a 9 x 5 pixel ramp: one pixel per 32 m.
    let (w, h) = (9u32, 5u32);
    let mut rgba = Vec::new();
    for _ in 0..h {
        for x in 0..w {
            let v = (x * 255 / (w - 1)) as u8;
            rgba.extend_from_slice(&[v, v, v, 255]);
        }
    }
    std::fs::write(
        dir.join("ramp.png"),
        engine_render::assets::encode_png(w, h, &rgba),
    )
    .unwrap();
    let mut agent = Agent::new(&dir, false);
    let scene = "world.scene.json";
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
            "terrain_tiles_create",
            json!({ "scene": scene, "name": "land", "tiles": [4, 2], "tile_cells": 64, "step_mm": 1,
                "folder": "tiles", "heights": "ramp.png", "follow_cells": false,
                "layers": [{ "color": [0.3, 0.5, 0.2], "numbers": [7] }, { "color": [0.5, 0.5, 0.5] }] }),
        )
        .unwrap();
    let id = made["entity"].as_u64().unwrap();
    assert_eq!(made["size_m"], json!([256.0, 128.0]));
    assert_eq!(made["files"], 8);
    assert!(dir.join("tiles/3_1.tile").is_file());
    // A stroke across the border of tiles (0, 0) and (1, 0) writes both into the file.
    let strokes = json!([
        { "mode": "raise", "x": 64, "z": 20, "radius": 8, "amount": 2000 },
        { "mode": "paint", "x": 64, "z": 20, "radius": 6, "amount": 255, "layer": 1 }
    ]);
    let edited = agent
        .call(
            "terrain_edit",
            json!({ "scene": scene, "entity": id, "strokes": strokes }),
        )
        .unwrap();
    assert!(edited["changed"].as_u64().unwrap() > 100, "{edited}");
    let text = std::fs::read_to_string(dir.join(scene)).unwrap();
    let file: Value = serde_json::from_str(&text).unwrap();
    let ent = file["entities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["id"] == id)
        .unwrap()
        .clone();
    assert_eq!(
        ent["components"]["TerrainTiles"]["edited"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let sample = agent
        .call(
            "terrain_sample",
            json!({ "scene": scene, "entity": id, "points": [[64, 20], [250, 100], [300, 0]] }),
        )
        .unwrap();
    assert_eq!(sample["samples"][0]["weights"], json!([0, 255, 0, 0]));
    assert!(sample["samples"][2]["height"].is_null(), "{sample}");
    // The ramp: 250 m of 256 is near the top of 65.535 m.
    let far = sample["samples"][1]["height"].as_f64().unwrap();
    assert!(far > 55.0 && far < 66.0, "{sample}");
    let info = agent
        .call("terrain_tiles_info", json!({ "scene": scene, "entity": id }))
        .unwrap();
    assert_eq!(info["loaded"], 8, "{info}");
    assert_eq!(info["edited_tiles"], 2);
    // A session strokes in place.
    let session = agent.call("session_start", json!({ "scene": scene })).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let undo = json!([{ "mode": "lower", "x": 64, "z": 20, "radius": 8, "amount": 2000 }]);
    agent
        .call(
            "terrain_edit",
            json!({ "session": session, "entity": id, "strokes": undo }),
        )
        .unwrap();
    let after = agent
        .call("terrain_tiles_info", json!({ "session": session, "entity": id }))
        .unwrap();
    // Raising and lowering by the same stroke undoes the heights; the paint stays.
    assert_eq!(after["edited_tiles"], 2, "{after}");
    assert!(after["tiles"][0]["version"].as_u64().unwrap() >= 1);
}
