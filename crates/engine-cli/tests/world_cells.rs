//! World cells with the whole engine (package WLD-11, decision 0377), on
//! `examples/world-cells/world.scene.json`: a walker crosses a 240 m world of 40 m cells.
//! Cells arrive switched off (no physics bodies) and get bodies when they go live; scripts ask
//! `engine.cells`; a lockstep pair with a late joiner loads the same cells; the operations
//! answer; and a bake of a large scene runs.

use engine_agent::Agent;
use engine_cells::{CellArriving, InCell, WorldCellState};
use engine_core::compose::GameState;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/world-cells/world.scene.json";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

/// Entities switched off while their cell arrives, and members of live cells.
fn counts(sim: &mut engine_core::Sim) -> (usize, usize) {
    let mut q = sim.world.query::<(&InCell, Option<&CellArriving>)>();
    let arriving = q.iter(&sim.world).filter(|(_, a)| a.is_some()).count();
    let all = q.iter(&sim.world).count();
    (arriving, all - arriving)
}

#[test]
fn arriving_cells_have_no_bodies_and_live_ones_do() {
    let a = Agent::new(repo(), true);
    let mut sim = a.load_sim(SCENE, 1).unwrap();
    let mut saw_arriving = false;
    for _ in 0..900 {
        sim.step();
        let (arriving, live) = counts(&mut sim);
        saw_arriving |= arriving > 0;
        // Each live cell has a ground collider and a crate; markers have no body, nor do the
        // entities of arriving cells. Physics lets go of a leaving cell's bodies in its next
        // step, so those may still count in the tick the cell left.
        let crates_and_grounds = live / 3 * 2;
        let tick = sim.tick();
        let leaving: usize = sim
            .events()
            .of_tick(tick)
            .filter(|e| e.kind == "cell_left")
            .map(|e| e.detail["count"].as_u64().unwrap_or(0) as usize / 3 * 2)
            .sum();
        let bodies = engine_physics::body_count(&sim.world);
        assert!(
            bodies >= crates_and_grounds && bodies <= crates_and_grounds + leaving,
            "tick {tick}: {bodies} bodies, {arriving} arriving, {live} live, {leaving} leaving"
        );
    }
    assert!(saw_arriving, "the walker should have caused arrivals");
    // The script's view of where it stands.
    let g = sim.world.resource::<GameState>().clone();
    assert_eq!(g.get("state"), Some(json!("live")));
    assert!(g.get("cell").is_some_and(|c| c["x"].is_i64()));
    assert!(matches!(g.get("band"), Some(Value::Number(_))));
}

#[test]
fn a_lockstep_pair_and_a_late_joiner_load_the_same_cells() {
    let mut a = Agent::new(repo(), true);
    let r = call(
        &mut a,
        "net_simulate",
        json!({"scene": SCENE, "players": 2, "ticks": 900, "late_join_at": 400}),
    );
    assert_eq!(r["all_equal"], true, "{r}");
}

#[test]
fn world_cells_info_reports_the_loaded_world() {
    let mut a = Agent::new(repo(), true);
    let r = call(
        &mut a,
        "world_cells_info",
        json!({"scene": SCENE, "ticks": 300, "x": 0, "z": 3}),
    );
    assert_eq!(r["cell_m"], 40.0);
    assert!(r["live"].as_u64().unwrap() >= 4, "{r}");
    assert_eq!(r["live_per_band"].as_array().unwrap().len(), 3);
    assert!(r["cell"].is_string());
    assert!(r.to_string().len() < 2048);
    let err = a
        .call("world_cells_info", json!({"scene": SCENE, "x": 1}))
        .unwrap_err();
    assert_eq!(err.0[0].code, "agent.bad_input");
}

#[test]
fn a_baked_scene_runs_with_its_cells() {
    let dir = engine_host::temp_dir("cells-bake-op").unwrap();
    let mut ents = vec![json!({"id": 1, "name": "walker", "components": {
        "Position": {"x": 10.0, "y": 0.0, "z": 10.0},
        "StreamAnchor": {"radius": 60.0, "keep": 10.0}}})];
    for i in 0..400u64 {
        ents.push(json!({"id": 10 + i, "components": {
            "Position": {"x": (i % 20) as f32 * 10.0 + 1.0, "y": 0.0, "z": (i / 20) as f32 * 10.0 + 1.0}}}));
    }
    let big = json!({"format": "marionette.scene", "version": 1, "entities": ents});
    std::fs::write(dir.path().join("big.scene.json"), big.to_string()).unwrap();
    let mut a = Agent::new(dir.path(), false);
    let r = call(
        &mut a,
        "world_cells_bake",
        json!({"scene": "big.scene.json", "out": "world.scene.json", "cell_m": 50.0}),
    );
    assert_eq!(r["moved"], 400, "{r}");
    assert_eq!(r["kept_in_main"], 1);
    assert_eq!(r["cells"], 16);
    let mut sim = a.load_sim("world.scene.json", 1).unwrap();
    sim.run(3);
    let st = sim.world.resource::<WorldCellState>().clone();
    assert!(st.live.len() >= 4);
    let (_, live) = counts(&mut sim);
    // Cells within 60 m of (10, 10): x and z from -1 to 1, of which (0..=1, 0..=1) hold rocks.
    assert_eq!(live, 100);
}
