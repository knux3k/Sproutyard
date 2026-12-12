//! Package WLD-18 (decision 0582) with the whole engine: the island made from one recipe
//! repeats with its pinned state hash and reference image, gives the same hash on one job
//! thread and on four, weather starts from the recipe's climate, and the two recipe
//! operations answer under 2 KB.

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

const RECIPE: &str = "examples/world-recipe/isle.world.json";

#[test]
fn the_island_repeats() {
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(repo(), false);
        let out = agent
            .call(
                "test_run",
                json!({ "path": "examples/world-recipe/world.test.json" }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

/// Tiles and the coarse grid are made on the job pool; the thread count never changes a bit
/// (the pool is fixed when a process starts, so each count is its own run of the binary).
#[test]
fn one_and_four_job_threads_give_the_same_hash() {
    let hash = |threads: &str| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"))
            .args([
                "run",
                "examples/world-recipe/world.scene.json",
                "--headless",
                "--ticks",
                "300",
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
fn weather_starts_from_the_recipes_climate() {
    let mut agent = Agent::new(repo(), false);
    // Points: the island's windward coast, its lee side, the warm south and the cool north.
    let out = agent
        .call(
            "weather_read",
            json!({ "scene": "examples/world-recipe/world.scene.json", "ticks": 10,
                "points": [[330, 250], [480, 250], [330, 40], [330, 480]] }),
        )
        .unwrap();
    let p = |i: usize, k: usize| out["points"][i][k].as_f64().unwrap();
    assert!(p(0, 5) > p(1, 5) + 0.2, "the lee is drier: {out}");
    assert!(p(2, 4) > p(3, 4) + 10.0, "warmth runs along z: {out}");
}

#[test]
fn preview_and_check_answer_under_2_kb() {
    let mut agent = Agent::new(repo(), false);
    let out = agent
        .call("world_recipe_preview", json!({ "path": RECIPE }))
        .unwrap();
    assert!(out.to_string().len() < 2048, "{out}");
    let land = out["preview"]["land"].as_f64().unwrap();
    assert!((0.35..=0.55).contains(&land), "{out}");
    let check = agent
        .call("world_recipe_check", json!({ "path": RECIPE }))
        .unwrap();
    assert_eq!(check["ok"], true, "{check}");
    assert_eq!(check["hash"], out["hash"]);
    let bad = agent
        .call(
            "world_recipe_preview",
            json!({ "path": RECIPE, "pictures": ["sky"] }),
        )
        .unwrap_err();
    assert!(bad.to_string().contains("sky"), "{bad}");
}
