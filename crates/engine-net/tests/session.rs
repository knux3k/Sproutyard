//! Whole sessions over the loopback network: every peer must end in the host's state.

use bevy_ecs::prelude::*;
use engine_core::builtin::{Position, SimClock};
use engine_core::module::Module;
use engine_core::scene::SceneId;
use engine_core::{Sim, Stage};
use engine_input::InputModule;
use engine_net::{DesyncBundle, LinkConditions, NetModule, SimulateOptions, simulate, simulate_each};
use std::path::PathBuf;
use std::sync::Arc;

fn make(seed: u64) -> Result<Sim, String> {
    make_with(seed, false)
}

/// The drift scene; `planted` adds [`Planted`], a system only this peer runs.
fn make_with(seed: u64, planted: bool) -> Result<Sim, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).map_err(|e| e.to_string())?;
    let mut modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    if planted {
        modules.push(Box::new(Planted));
    }
    Sim::with_modules(&text, Some("drift.scene.json"), seed, Arc::new(modules), root)
        .map_err(|e| e.to_string())
}

/// A system that is not the same on every peer, the way a platform difference or a build
/// mismatch is: from tick 75 on it nudges the anchor (entity 1, which nothing else moves).
struct Planted;

/// The tick the planted system first acts in; its change shows after that tick's step.
const PLANT_TICK: u64 = 75;

fn nudge(clock: Res<SimClock>, mut q: Query<(&SceneId, &mut Position)>) {
    if clock.tick < PLANT_TICK {
        return;
    }
    for (id, mut p) in &mut q {
        if id.0 == 1 {
            p.x += 0.001;
        }
    }
}

impl Module for Planted {
    fn name(&self) -> &'static str {
        "planted"
    }
    fn add_systems(&self, schedule: &mut Schedule) {
        schedule.add_systems(nudge.in_set(Stage::Effects));
    }
}

#[test]
fn four_players_bad_network_stay_in_step() {
    let opts = SimulateOptions {
        players: 4,
        ticks: 600,
        seed: 5,
        link: LinkConditions {
            latency_ms: 80.0,
            jitter_ms: 40.0,
            loss: 0.10,
            duplicate: 0.05,
        },
        hash_interval: 30,
        input_change: 0.1,
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert!(
        r.hash_checks >= 3 * 600 / 30 - 3,
        "hashes were compared: {}",
        r.hash_checks
    );
    assert!(r.desyncs.is_empty());
    for p in &r.peers {
        assert!(p.max_behind < 40, "lag stays bounded: {p:?}");
    }
    // Same inputs: same run, byte for byte.
    assert_eq!(simulate(&opts, &make).unwrap(), r);
}

#[test]
fn late_join_and_drop() {
    let opts = SimulateOptions {
        players: 3,
        ticks: 400,
        seed: 9,
        late_join_at: Some(150),
        drop_slot: Some(2),
        drop_at: Some(100),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.peers.len(), 3);
    assert!(r.peers[1].final_hash.is_none(), "dropped peer");
    let joined = &r.peers[2];
    assert_eq!(joined.final_hash.as_deref(), Some(r.host_hash.as_str()));
    // The joiner took the slot freed by the dropped player once the host timed it out, or a
    // new one: either way it is a real slot.
    assert!(joined.slot < 8);
}

#[test]
fn a_desync_is_reported() {
    // Each peer loads with its own seed: the drift scene diverges at once.
    let seeds = std::sync::atomic::AtomicU64::new(0);
    let make_bad = |_seed: u64| make(seeds.fetch_add(1, std::sync::atomic::Ordering::SeqCst));
    let opts = SimulateOptions {
        players: 2,
        ticks: 200,
        hash_interval: 20,
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make_bad).unwrap();
    assert!(!r.all_equal);
    assert!(!r.desyncs.is_empty());
    assert_eq!(r.desyncs[0], (1, 20), "first check catches it, with the slot");
}

#[test]
fn a_watcher_joins_late_and_stays_in_step() {
    let opts = SimulateOptions {
        players: 2,
        ticks: 400,
        seed: 3,
        watchers: 2,
        watch_join_at: Some(120),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    let watchers: Vec<_> = r
        .peers
        .iter()
        .filter(|p| p.slot == engine_net::lockstep::WATCHER_SLOT)
        .collect();
    assert_eq!(watchers.len(), 2);
    for w in watchers {
        assert_eq!(w.final_hash.as_deref(), Some(r.host_hash.as_str()));
    }
    // A watcher takes no player slot: the same session without it hashes the same.
    let without = simulate(&SimulateOptions { watchers: 0, ..opts }, &make).unwrap();
    assert_eq!(without.host_hash, r.host_hash);
}

/// Ten minutes of play (36,000 ticks at 60 Hz) over a lossy link with a player and a watcher:
/// the watcher's hash is compared every 60 ticks and never differs.
#[test]
fn a_watcher_stays_in_step_for_ten_minutes() {
    let opts = SimulateOptions {
        players: 2,
        ticks: 36_000,
        seed: 11,
        watchers: 1,
        watch_join_at: Some(600),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert!(r.desyncs.is_empty(), "{:?}", r.desyncs);
    // The watcher's hashes were checked all the way (one per hash interval).
    assert!(r.hash_checks >= 35_000 / 60, "hash checks: {}", r.hash_checks);
}

/// NET-8 (decision 0575): one peer runs a system the others do not. The desync report names
/// the tick it first acted in and the component and field it changed.
#[test]
fn a_desync_report_names_the_planted_system() {
    let opts = SimulateOptions {
        players: 3,
        ticks: 300,
        seed: 4,
        hash_interval: 30,
        desync_reports: true,
        ..SimulateOptions::default()
    };
    // Peer 2 (the second client) is the odd one.
    let (r, bundles) = simulate_each(&opts, &|seed, peer| make_with(seed, peer == 2)).unwrap();
    assert!(!r.all_equal);
    assert!(r.desync_errors.is_empty(), "{:?}", r.desync_errors);
    assert_eq!(
        r.desyncs.first().map(|d| d.1),
        Some(90),
        "first check after tick 75"
    );
    assert!(
        r.desyncs.iter().all(|d| d.0 == 2),
        "only the planted peer: {:?}",
        r.desyncs
    );
    assert_eq!(
        r.desync_reports.len(),
        1,
        "one report per peer: {:#?}",
        r.desync_reports
    );
    let d = &r.desync_reports[0];
    assert_eq!(d.slots, (0, 2));
    assert_eq!(
        (d.last_equal_tick, d.first_tick, d.tick),
        (Some(PLANT_TICK), PLANT_TICK + 1, 90)
    );
    assert_eq!(d.first_types, vec!["Position".to_string()]);
    assert_eq!(d.owners.get("Position").map(String::as_str), Some("core"));
    let first = &d.differences[0];
    assert_eq!(
        (first.entity, first.component.as_str(), first.field.as_str()),
        (Some(1), "Position", "/x")
    );
    assert!(
        d.same_inputs && d.same_start && d.replayed_same == (true, true),
        "{d:#?}"
    );
    // Two bundles (host and the planted peer), each bounded and readable from its bytes.
    assert_eq!(bundles.len(), 2);
    for b in &bundles {
        let bytes = b.encode();
        assert!(bytes.len() < 256 * 1024, "{} bytes", bytes.len());
        assert_eq!(&DesyncBundle::decode(&bytes).unwrap(), b);
        assert_eq!((b.agreed_tick, b.tick, b.rows.len()), (60, 90, 30));
    }
    // A run without reports gives the same session (the reports change nothing).
    let plain = simulate_each(
        &SimulateOptions {
            desync_reports: false,
            ..opts
        },
        &|seed, peer| make_with(seed, peer == 2),
    )
    .unwrap()
    .0;
    assert_eq!(plain.desyncs, r.desyncs);
    assert_eq!(plain.host_hash, r.host_hash);
}

#[test]
fn the_host_leaves_and_the_lowest_slot_takes_over() {
    let opts = SimulateOptions {
        players: 4,
        ticks: 900,
        seed: 21,
        link: LinkConditions {
            latency_ms: 60.0,
            jitter_ms: 20.0,
            loss: 0.05,
            duplicate: 0.01,
        },
        hash_interval: 30,
        host_drop_at: Some(300),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.migrations.len(), 1, "{r:#?}");
    let (slot, at) = r.migrations[0];
    assert_eq!(slot, 1, "the lowest slot left");
    assert!(
        at <= 300 && at > 250,
        "carries on from the last frame it had: {at}"
    );
    // Slots 2 and 3 finish in the new host's state, the old host is listed without a hash.
    let finished: Vec<u8> = r
        .peers
        .iter()
        .filter(|p| p.final_hash.is_some())
        .map(|p| p.slot)
        .collect();
    assert_eq!(finished, vec![2, 3]);
    assert!(r.peers.iter().any(|p| p.slot == 0 && p.final_hash.is_none()));
    assert!(r.desyncs.is_empty());
    assert!(r.hash_checks > 0);
    assert_eq!(simulate(&opts, &make).unwrap(), r, "same run, byte for byte");
}

#[test]
fn a_dropped_player_rejoins_its_slot_within_the_grace_time() {
    let opts = SimulateOptions {
        players: 3,
        ticks: 900,
        seed: 4,
        drop_slot: Some(1),
        drop_at: Some(100),
        // The host notices after its 3 s time-out (tick ~280); the slot is kept 30 s.
        rejoin_at: Some(400),
        late_join_at: Some(350),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.rejoined_slot, Some(1), "{r:#?}");
    // The late joiner did not take the kept slot.
    let late = r
        .peers
        .iter()
        .find(|p| p.slot != 1 && p.slot != 2 && p.final_hash.is_some());
    assert!(late.is_some_and(|p| p.slot == 3), "{r:#?}");
}

#[test]
fn after_the_grace_time_a_rejoin_is_a_new_slot() {
    let opts = SimulateOptions {
        players: 3,
        ticks: 700,
        seed: 4,
        drop_slot: Some(1),
        drop_at: Some(100),
        rejoin_grace_ms: 1000,
        rejoin_at: Some(500),
        late_join_at: Some(450),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    // The late joiner took slot 1 once it was free again; the rejoin got a new one.
    assert_eq!(r.rejoined_slot, Some(3), "{r:#?}");
}

#[test]
fn the_host_and_the_next_in_line_both_leave() {
    // Slot 1 vanishes first, but the host has not timed it out when it vanishes too: the
    // survivors try slot 1, give up on it after one more time-out and follow slot 2.
    let opts = SimulateOptions {
        players: 4,
        ticks: 1200,
        seed: 8,
        drop_slot: Some(1),
        drop_at: Some(250),
        host_drop_at: Some(300),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(
        r.migrations.iter().map(|m| m.0).collect::<Vec<_>>(),
        vec![2],
        "{r:#?}"
    );
    let finished: Vec<u8> = r
        .peers
        .iter()
        .filter(|p| p.final_hash.is_some())
        .map(|p| p.slot)
        .collect();
    assert_eq!(finished, vec![3]);
}
