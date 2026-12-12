//! Package WLD-4 (decisions 0431, 0432): the meadow example repeats with its pinned state hash
//! and reference image, `scatter_preview` answers the same counts for a file and a session,
//! and turning the wind off gives the image of a still meadow, pixel for pixel.

use engine_agent::Agent;
use engine_render::Offscreen;
use engine_render::extract::extract;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

#[test]
fn the_meadow_repeats() {
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(root(), false);
        let out = agent
            .call("test_run", json!({ "path": "examples/scatter-meadow.test.json" }))
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

#[test]
fn the_preview_counts_a_file_and_a_session_alike() {
    let mut agent = Agent::new(root(), false);
    let scene = "examples/scatter-meadow.scene.json";
    let file = agent.call("scatter_preview", json!({ "scene": scene })).unwrap();
    let grass = &file["scatters"][0];
    assert_eq!(grass["entity"], 4);
    assert!(grass["copies"].as_u64().unwrap() > 90_000, "{grass}");
    assert!(grass["dropped"][3].as_u64().unwrap() > 0, "the mask leaves gaps");
    assert_eq!(file["scatters"][2]["colliders"], file["scatters"][2]["copies"]);
    assert!(file.to_string().len() < 2048, "the answer stays short");
    let session = agent.call("session_start", json!({ "scene": scene })).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    let live = agent
        .call("scatter_preview", json!({ "session": session, "entity": 4 }))
        .unwrap();
    assert_eq!(live["scatters"][0]["hash"], grass["hash"]);
    assert_eq!(live["scatters"][0]["counts"], grass["counts"]);
    let err = agent
        .call("scatter_preview", json!({ "scene": scene, "entity": 1 }))
        .unwrap_err();
    assert!(
        format!("{err:?}").contains("no entity 1 with a Scatter"),
        "{err:?}"
    );
}

/// Package WLD-17 (decision 0581): the forest whose copies are state repeats with its pinned
/// hash and image, a ray from the camera's centre names the copy the image shows there, and
/// the operations take, put, plant, stage, find and count in a session.
#[test]
fn the_forest_repeats_and_its_copies_are_rows() {
    let mut agent = Agent::new(root(), false);
    let out = agent
        .call("test_run", json!({ "path": "examples/scatter-forest.test.json" }))
        .unwrap();
    assert_eq!(out["failed"], 0, "{out}");
    let scene = "examples/scatter-forest.scene.json";
    // The camera stands at (0, 2.5, 24) looking at (0, 1.5, 0): the centre of the reference
    // image is the bush this names.
    let ray = json!({"origin": [0.0, 2.5, 24.0], "direction": [0.0, -1.0, -24.0], "max": 60.0});
    let hit = agent
        .call(
            "scatter_find",
            json!({ "scene": scene, "ticks": 240, "ray": ray }),
        )
        .unwrap();
    let row = &hit["rows"][0];
    assert_eq!(
        (row["scatter"].as_u64(), row["row"].as_u64(), row["item"].as_u64()),
        (Some(3), Some(127), Some(1)),
        "{hit}"
    );
    let counted = agent
        .call(
            "scatter_count",
            json!({ "scene": scene, "ticks": 240, "scatter": 3 }),
        )
        .unwrap();
    assert_eq!(counted["added"], 2, "the carried tree and a seedling: {counted}");
    assert_eq!(counted["stages"]["2"], 1, "one stump");

    let session = agent.call("session_start", json!({ "scene": scene })).unwrap()["session"]
        .as_str()
        .unwrap()
        .to_string();
    agent
        .call("session_step", json!({ "session": session, "ticks": 2 }))
        .unwrap();
    let near = agent
        .call(
            "scatter_find",
            json!({ "session": session, "scatter": 3, "near": [10.0, 0.0, -10.0, 6.0], "limit": 2 }),
        )
        .unwrap();
    assert!(near["more"].as_bool().unwrap(), "{near}");
    let r = near["rows"][0]["row"].as_u64().unwrap();
    let taken = agent
        .call(
            "scatter_take",
            json!({ "session": session, "scatter": 3, "row": r }),
        )
        .unwrap();
    let e = taken["entity"].as_u64().unwrap();
    let back = agent
        .call("scatter_put", json!({ "session": session, "put": e }))
        .unwrap();
    assert_eq!(back["row"].as_u64(), Some(r), "the row keeps its id");
    let planted = agent
        .call("scatter_put", json!({ "session": session, "scatter": 3, "plant": {"item": 0, "stage": 1, "at": [12.0, 0.0, -12.0]} }))
        .unwrap();
    assert_eq!(planted["row"].as_u64(), Some(1 << 32));
    let staged = agent
        .call(
            "scatter_set_stage",
            json!({ "session": session, "scatter": 3, "stage": 2, "item": 0, "near": [10.0, -10.0, 6.0] }),
        )
        .unwrap();
    assert!(staged["rows"].as_u64().unwrap() > 0, "{staged}");
    let err = agent
        .call(
            "scatter_take",
            json!({ "session": session, "scatter": 3, "row": 99_999_999u64 }),
        )
        .unwrap_err();
    assert!(format!("{err:?}").contains("has no row"), "{err:?}");
    assert!(
        near.to_string().len() < 2048 && counted.to_string().len() < 2048,
        "short answers"
    );
}

/// Renders the meadow with `wind` as its `Wind` (none when `None`) after 90 ticks.
fn render(gpu: &engine_render::Gpu, wind: Option<Value>) -> Vec<u8> {
    let path = root().join("examples/scatter-meadow.scene.json");
    let mut scene: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    match wind {
        Some(w) => scene["resources"]["Wind"] = w,
        None => {
            scene["resources"].as_object_mut().unwrap().remove("Wind");
        }
    }
    let engine = engine_agent::engine::Engine::standard();
    let mut sim = engine
        .load_text(&scene.to_string(), None, 1, &root().join("examples"))
        .unwrap_or_else(|e| panic!("{e}"));
    sim.run(90);
    let mut off = Offscreen::new(gpu, 320, 180, 1, root().join("examples"));
    off.render(gpu, &extract(&sim.world), None).unwrap();
    off.read_pixels(gpu).unwrap()
}

#[test]
fn turning_the_wind_off_gives_the_still_image() {
    let gpu = match engine_render::Gpu::headless() {
        Ok(g) => g,
        Err(e) if std::env::var("SPROUTYARD_REQUIRE_GPU").as_deref() != Ok("1") => {
            eprintln!("skipping GPU test: {e}");
            return;
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    };
    let still = render(&gpu, None);
    let calm = render(
        &gpu,
        Some(json!({"direction": {"x": 0.8, "y": 0.0, "z": -0.6}, "strength": 0.0, "gustiness": 0.5})),
    );
    let windy = render(
        &gpu,
        Some(json!({"direction": {"x": 0.8, "y": 0.0, "z": -0.6}, "strength": 7.0, "gustiness": 0.5})),
    );
    assert!(still == calm, "still air draws exactly what no wind draws");
    let moved = still
        .chunks(4)
        .zip(windy.chunks(4))
        .filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 8))
        .count();
    assert!(moved > 2000, "the wind bends the grass: {moved} pixels changed");
}
