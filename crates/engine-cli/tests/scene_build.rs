//! A scene change whose world is built on another thread (decision 0909) plays the same game:
//! the levels example, scripts and physics included, gives the same state hash at every tick
//! and the same input recording whether the change loads inside the step or on the build
//! thread while frames go on.
#![cfg(all(feature = "script", feature = "physics"))]

use engine_agent::engine;
use engine_core::Sim;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const LEVEL1: &str = "examples/levels/level1.scene.json";
const INPUT: &str = "examples/levels/levels.inputs.json";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Plays 180 ticks of the levels example (one scene change, at tick 50). `held`: the change
/// is held and its world built on the build thread while "frames" of 1 ms pass, as a window
/// or headset does. Returns every tick's state hash, the input recording and the frames the
/// build took.
fn play(held: bool) -> (Vec<String>, String, u32) {
    let mut sim: Sim = engine::load_file(&root().join(LEVEL1), LEVEL1, 1).unwrap();
    engine::feed_file(&mut sim, &root().join(INPUT), INPUT).unwrap();
    sim.hold_scene_changes(held);
    let mut hashes = Vec::new();
    let mut frames = 0;
    for _ in 0..180 {
        sim.step();
        if held && sim.begin_scene_change(None) {
            let end = Instant::now() + Duration::from_secs(60);
            while sim.poll_build().is_none() {
                assert!(Instant::now() < end, "the build never ended");
                std::thread::sleep(Duration::from_millis(1));
                frames += 1;
            }
        }
        hashes.push(sim.state_hash());
    }
    let recording = serde_json::to_string(&engine_input::recording(&sim.world)).unwrap();
    (hashes, recording, frames)
}

#[test]
fn a_change_built_on_the_build_thread_gives_the_same_hashes_and_recording() {
    let (plain, plain_rec, _) = play(false);
    let (held, held_rec, frames) = play(true);
    assert!(frames > 0, "the build ran while the caller went on");
    for (t, (a, b)) in plain.iter().zip(&held).enumerate() {
        assert_eq!(a, b, "tick {}", t + 1);
    }
    assert_eq!(plain.len(), 180);
    assert_eq!(plain_rec, held_rec);
    // The example's pinned end state (levels.test.json).
    assert_eq!(
        held[179],
        "97601c103193a3edf5d2571d4b755618b05ebc13a8aeeac317b9051699e72d43"
    );
}

/// A close the game hears (614's `window.close`, a recorded direct action queued by the
/// window for the next tick) that arrives while the next world is built reaches the new world
/// at that tick, exactly as when it arrives after a change made in place.
#[test]
fn an_action_queued_during_a_build_reaches_the_new_world_at_its_tick() {
    let close = |tick: u64| engine_input::InputEvent {
        tick,
        action: Some("window.close".into()),
        value: 1.0,
        ..Default::default()
    };
    let mut results = Vec::new();
    for held in [false, true] {
        let mut sim: Sim = engine::load_file(&root().join(LEVEL1), LEVEL1, 1).unwrap();
        engine::feed_file(&mut sim, &root().join(INPUT), INPUT).unwrap();
        sim.hold_scene_changes(held);
        sim.run(51);
        if held {
            // The change asked at tick 50 is being built.
            assert!(sim.begin_scene_change(None));
            assert!(sim.building());
        }
        let tick = sim.tick();
        engine_input::feed(&mut sim.world, &[close(tick)]).unwrap();
        if held {
            while sim.poll_build().is_none() {
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        sim.step();
        let heard = sim
            .world
            .resource::<engine_input::DeviceState>()
            .direct
            .get("window.close")
            .copied();
        assert_eq!(heard, Some(1.0), "held: {held}");
        let recording = serde_json::to_string(&engine_input::recording(&sim.world)).unwrap();
        results.push((sim.state_hash(), recording));
    }
    assert_eq!(results[0], results[1]);
}
