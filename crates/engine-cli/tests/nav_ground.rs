//! Package NAV-6 (decision 0494) with real terrain: `examples/nav-ground-pit` (a script digs a
//! trench across three walkers' way at tick 30; they go round its ends and arrive) and
//! `examples/nav-ground-ramp` (the walkers wait below a mesa until a script lays a ramp up
//! it, then climb it), as scenario files with pinned hashes, and tick by tick: no walker is
//! ever in the trench, and the runs give the same hash on 1 and 4 threads.

use engine_agent::Agent;
use engine_core::Sim;
use engine_core::scene::SceneId;
use engine_core::spatial::Transform;
use engine_jobs::Jobs;
use serde_json::json;
use std::path::{Path, PathBuf};

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn load(name: &str, threads: usize) -> Sim {
    let text = std::fs::read_to_string(examples().join(name)).unwrap();
    let mut sim =
        Sim::with_modules(&text, Some(name), 1, engine_agent::engine::modules(), examples()).unwrap();
    sim.world.insert_resource(Jobs::with_threads(threads));
    sim
}

fn walkers(sim: &mut Sim) -> Vec<(u64, [f32; 3])> {
    let mut q = sim.world.query::<(&SceneId, &Transform)>();
    let mut v: Vec<(u64, [f32; 3])> = q
        .iter(&sim.world)
        .filter(|(i, _)| i.0 >= 100)
        .map(|(i, t)| (i.0, [t.translation.x, t.translation.y, t.translation.z]))
        .collect();
    v.sort_by_key(|w| w.0);
    v
}

#[test]
fn the_pit_and_ramp_scenarios_pass_with_their_hashes() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut agent = Agent::new(&root, false);
    for name in ["nav-ground-pit", "nav-ground-ramp"] {
        let out = agent
            .call(
                "test_run",
                json!({ "path": format!("examples/{name}.test.json") }),
            )
            .unwrap();
        assert_eq!(out["failed"], 0, "{name}: {out}");
        assert_eq!(out["passed"], 1, "{name}: {out}");
    }
}

#[test]
fn walkers_never_enter_the_trench_and_runs_repeat_on_four_threads() {
    let mut sim = load("nav-ground-pit.scene.json", 1);
    for t in 0..900 {
        sim.step();
        if t < 40 {
            continue;
        }
        for (id, p) in walkers(&mut sim) {
            // The trench: x = 0, z from -6 to 6, strokes of 2.5 m; its floor 3 m down.
            assert!(
                p[1] > 0.3,
                "tick {t}: walker {id} went down into the trench at {p:?}"
            );
        }
    }
    let one = sim.state_hash();
    let mut four = load("nav-ground-pit.scene.json", 4);
    for _ in 0..900 {
        four.step();
    }
    assert_eq!(one, four.state_hash());
}

#[test]
fn walkers_climb_the_ramp_once_it_is_raised() {
    let mut sim = load("nav-ground-ramp.scene.json", 1);
    for _ in 0..110 {
        sim.step();
    }
    for (id, p) in walkers(&mut sim) {
        assert!(p[0] < 5.5 && p[1] < 0.6, "walker {id} below the mesa: {p:?}");
    }
    for _ in 0..800 {
        sim.step();
    }
    for (id, p) in walkers(&mut sim) {
        assert!(p[1] > 2.4, "walker {id} on the mesa: {p:?}");
    }
}
