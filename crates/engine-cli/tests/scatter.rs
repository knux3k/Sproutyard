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
