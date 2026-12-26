//! NET-19 (decision 0814): a world that has run for weeks. Each scene of the hash set without
//! recorded input is started through a save at tick 2^32 and at four weeks of 60 ticks a
//! second, and run on one thread and on four: the hashes must match, and the clock must move
//! one tick a step there. (Scenes with recorded input are run without it: their input is
//! keyed from tick 0.) A clock that loses whole ticks far out shows up as a mismatch or as a
//! state that stops changing; decision 0814 lists the `f32` clocks and their limits.

use engine_jobs::Jobs;
use engine_save::{Pending, SaveInfo};
use serde_json::Value;
use std::path::{Path, PathBuf};

const FAR: [u64; 2] = [1 << 32, 145_152_000];
const TICKS: u64 = 120;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn run_from(agent: &engine_agent::Agent, scene: &str, seed: u64, tick: u64, threads: usize) -> (String, u64) {
    let mut sim = agent.load_sim(scene, seed).unwrap();
    sim.world.resource_mut::<engine_core::builtin::SimClock>().tick = tick;
    let registry = engine_core::module::registry_with(sim.modules());
    let file = Pending::capture(&mut sim, SaveInfo::default())
        .into_file(&registry, 0)
        .unwrap();
    let mut far = agent.load_sim(scene, seed).unwrap();
    engine_save::restore(&mut far, file).unwrap();
    far.world.insert_resource(Jobs::with_threads(threads));
    far.run(TICKS);
    (far.state_hash(), far.tick())
}

#[test]
fn scenes_far_into_their_clock_hash_the_same_on_any_thread_count() {
    let agent = engine_agent::Agent::new(repo(), true);
    let set: Value =
        serde_json::from_str(&std::fs::read_to_string(repo().join("determinism/hashset.json")).unwrap())
            .unwrap();
    let mut ran = 0;
    for r in set["runs"].as_array().unwrap() {
        let (name, scene) = (r["name"].as_str().unwrap(), r["scene"].as_str().unwrap());
        let seed = r["seed"].as_u64().unwrap_or(1);
        for tick in FAR {
            let (one, at) = run_from(&agent, scene, seed, tick, 1);
            let (four, _) = run_from(&agent, scene, seed, tick, 4);
            assert_eq!(at, tick + TICKS, "{name} from {tick}: one tick a step");
            assert_eq!(one, four, "{name} from tick {tick}: one thread and four differ");
        }
        ran += 1;
    }
    assert!(ran >= 30, "the hash set's scenes ran: {ran}");
}
