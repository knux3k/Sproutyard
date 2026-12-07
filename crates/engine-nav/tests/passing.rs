//! Crowds that pass each other (decisions 0490 and 0491, package NAV-4). The crossing is
//! `examples/nav-passing-crowd.scene.json`: the 1,000 agents of `nav-flat-crowd` (four
//! streams that meet head-on in the gaps of two walls and a field of pillars), each with a
//! `NavPassing`. Without it 948 of them arrive in 200 s; with it all of them in 80 s
//! (decision 0490 has the measurements).

use engine_core::Sim;
use engine_jobs::Jobs;
use engine_nav::{NavAgentState, NavStatus};
use std::sync::Arc;

fn modules() -> engine_core::Modules {
    Arc::new(vec![
        Box::new(engine_input::InputModule) as Box<dyn engine_core::Module>,
        Box::new(engine_physics::PhysicsModule),
        Box::new(engine_nav::NavModule),
    ])
}

fn example(name: &str) -> Sim {
    let dir = std::path::PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples"));
    let text = std::fs::read_to_string(dir.join(name)).unwrap();
    Sim::with_modules(&text, Some(name), 1, modules(), dir).unwrap()
}

fn arrived(sim: &mut Sim) -> usize {
    let mut q = sim.world.query::<&NavAgentState>();
    q.iter(&sim.world)
        .filter(|s| s.status == NavStatus::Arrived)
        .count()
}

const CROSSING: &str = "nav-passing-crowd.scene.json";

/// The stated time: every agent of the crossing has arrived within 100 s (6,000 ticks).
/// Measured: all by 80 s.
#[test]
fn in_the_crossing_every_agent_arrives_within_100_seconds() {
    let mut sim = example(CROSSING);
    let mut count = 0;
    for t in 1..=6_000u32 {
        sim.step();
        if t % 600 == 0 {
            count = arrived(&mut sim);
            if count == 1_000 {
                return;
            }
        }
    }
    panic!("{count} of 1,000 arrived in 100 s");
}

/// One and four job threads give the same state, and so does a restored snapshot, in the
/// thick of the crossing (jams found, detours planned, corners taken by sight).
#[test]
fn passing_runs_match_on_one_and_many_threads_and_after_a_snapshot() {
    let run = |threads: usize| {
        let mut sim = example(CROSSING);
        sim.world.insert_resource(Jobs::with_threads(threads));
        for _ in 0..1_800 {
            sim.step();
        }
        sim.state_hash()
    };
    let one = run(1);
    assert_eq!(one, run(4));
    let mut a = example(CROSSING);
    for _ in 0..1_200 {
        a.step();
    }
    let snap = a.save_state();
    for _ in 0..600 {
        a.step();
    }
    let mut b = example(CROSSING);
    b.restore(&snap).unwrap();
    for _ in 0..600 {
        b.step();
    }
    assert_eq!(a.state_hash(), b.state_hash());
    assert_eq!(a.state_hash(), one);
}
