//! Rollback sessions over the loopback network (decision 0566): every player must confirm
//! every tick and end in the same state.

use engine_core::Sim;
use engine_core::module::Module;
use engine_input::InputModule;
use engine_net::{LinkConditions, NetMode, NetModule, SimulateOptions, simulate};
use std::path::PathBuf;
use std::sync::Arc;

fn make(seed: u64) -> Result<Sim, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).map_err(|e| e.to_string())?;
    let modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    Sim::with_modules(&text, Some("drift.scene.json"), seed, Arc::new(modules), root)
        .map_err(|e| e.to_string())
}

fn opts(ticks: u64) -> SimulateOptions {
    SimulateOptions {
        players: 2,
        ticks,
        seed: 3,
        link: LinkConditions {
            latency_ms: 120.0,
            jitter_ms: 10.0,
            loss: 0.02,
            duplicate: 0.0,
        },
        hash_interval: 60,
        input_change: 0.05,
        mode: NetMode::Rollback,
        ..SimulateOptions::default()
    }
}

#[test]
fn two_players_120ms_2pct_loss_agree() {
    let r = simulate(&opts(1_200), &make).unwrap();
    let rb = r.rollback.clone().unwrap();
    eprintln!("{r:#?}");
    assert!(r.all_equal, "{r:#?}");
    assert!(r.desyncs.is_empty());
    assert!(r.hash_checks >= 2 * (1_200 / 60 - 2), "{}", r.hash_checks);
    assert!(rb.rollbacks_per_second > 1.0, "{rb:?}");
    assert!(rb.max_depth <= 12, "{rb:?}");
}

/// The package's proof (roadmap NET-2): ten minutes of play at 60 ticks per second.
#[test]
fn ten_minutes_two_players_120ms_2pct_loss_agree() {
    let r = simulate(&opts(36_000), &make).unwrap();
    let rb = r.rollback.clone().unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert!(r.desyncs.is_empty());
    assert!(r.hash_checks >= 2 * (36_000 / 60 - 2), "{}", r.hash_checks);
    assert!(rb.max_depth <= 12, "{rb:?}");
    // Players never had to wait for each other.
    assert_eq!(rb.stalls, 0, "{rb:?}");
}

#[test]
fn input_delay_makes_fewer_shallower_rollbacks() {
    let none = simulate(&opts(1_200), &make).unwrap().rollback.unwrap();
    let delayed = simulate(
        &SimulateOptions {
            input_delay: 3,
            ..opts(1_200)
        },
        &make,
    )
    .unwrap();
    assert!(delayed.all_equal, "{delayed:#?}");
    let delayed = delayed.rollback.unwrap();
    assert!(delayed.mean_depth + 2.0 < none.mean_depth, "{none:?} {delayed:?}");
}

#[test]
fn lockstep_only_settings_are_refused() {
    let e = simulate(
        &SimulateOptions {
            watchers: 1,
            ..opts(60)
        },
        &make,
    )
    .unwrap_err();
    assert!(e.contains("fixed roster"), "{e}");
}
