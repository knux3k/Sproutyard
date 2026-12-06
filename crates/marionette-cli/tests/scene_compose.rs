//! Package CORE-5 (decisions 0348, 0349): the levels example plays both levels with a shared
//! HUD scene added to each, and its game state outlives the scene change and a save.
#![cfg(all(feature = "script", feature = "physics"))]

use marionette_agent::{Agent, engine};
use marionette_core::Sim;
use marionette_core::compose::GameState;
use serde_json::json;
use std::path::{Path, PathBuf};

const LEVEL1: &str = "examples/levels/level1.scene.json";
const INPUT: &str = "examples/levels/levels.inputs.json";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn game(sim: &Sim) -> String {
    sim.world.resource::<GameState>().data.clone()
}

#[test]
fn the_levels_scenario_plays_both_levels_and_runs_repeat() {
    let mut hashes = Vec::new();
    for _ in 0..2 {
        let mut agent = Agent::new(root(), false);
        let out = agent
            .call("test_run", json!({ "path": "examples/levels/levels.test.json" }))
            .unwrap();
        assert_eq!(out["failed"], 0, "{out}");
        assert_eq!(out["passed"], 1, "{out}");
        hashes.push(out["results"][0]["state_hash"].clone());
    }
    assert_eq!(hashes[0], hashes[1]);
}

/// Level 1 with the example's scripted presses, run to `tick`.
fn played(tick: u64) -> Sim {
    let mut sim = engine::load_file(&root().join(LEVEL1), LEVEL1, 1).unwrap();
    engine::feed_file(&mut sim, &root().join(INPUT), INPUT).unwrap();
    sim.run(tick);
    sim
}

#[test]
fn game_state_survives_the_change_and_a_save_in_the_second_level() {
    // The third press (tick 50) ends level 1; by tick 100 two coins of level 2 are taken.
    let mut sim = played(100);
    assert_eq!(game(&sim), r#"{"level":2,"score":50}"#);
    let snap = sim.save_state();
    let mut back = engine::load_file(&root().join(LEVEL1), LEVEL1, 1).unwrap();
    back.restore(&snap).unwrap();
    assert_eq!(game(&back), game(&sim));
    sim.run(80);
    back.run(80);
    assert_eq!(game(&back), r#"{"level":2,"score":70,"won":true}"#);
    assert_eq!(back.state_hash(), sim.state_hash());
    assert_eq!(sim.state_hash(), played(180).state_hash());
}

#[test]
fn a_script_adds_and_removes_a_scene_by_tag() {
    // The cycle example's script adds its 1,000-collider scene on ticks 0 and 6 and removes it
    // on tick 3, each after the tick that asked.
    const CYCLE: &str = "examples/levels/cycle.scene.json";
    let mut sim = engine::load_file(&root().join(CYCLE), CYCLE, 1).unwrap();
    let marked = |sim: &mut Sim| {
        sim.world
            .query::<&marionette_core::compose::FromScene>()
            .iter(&sim.world)
            .count()
    };
    sim.run(1);
    assert_eq!(marked(&mut sim), 1000);
    sim.run(3);
    assert_eq!(marked(&mut sim), 0);
    sim.run(3);
    assert_eq!(marked(&mut sim), 1000);
    let kinds: Vec<&str> = sim
        .events()
        .events
        .iter()
        .map(|e| e.kind.as_str())
        .filter(|k| k.starts_with("scene_") || *k == "script_error")
        .collect();
    assert_eq!(kinds, ["scene_added", "scene_removed", "scene_added"]);
}
