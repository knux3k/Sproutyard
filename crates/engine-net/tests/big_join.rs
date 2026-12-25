//! Joining a big world (decision 0815): the snapshot is copied on the host's tick, packed
//! and compressed off it, and sent in parts at a set rate after the frames, with progress on
//! both sides. A world of 30,000 entities is joined over 5 Mbit/s links at 150 ms round trips
//! and 5% loss, and the players already in it do not fall further behind.

use engine_core::Sim;
use engine_core::module::Module;
use engine_input::InputModule;
use engine_net::sim::{MAX_UNPACKED, PACKED_MAGIC, encode_snapshot, pack_snapshot, restore_snapshot};
use engine_net::{LinkConditions, NetModule, SimulateOptions, SimulateReport, simulate};
use std::path::PathBuf;
use std::sync::Arc;

/// Rocks lying about: one entity each, a position with three decimals, no system moving them.
const ROCKS: u64 = 30_000;

/// The drift scene with [`ROCKS`] entities more.
fn big_scene() -> String {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).unwrap();
    let mut scene: serde_json::Value = serde_json::from_str(&text).unwrap();
    let list = scene["entities"].as_array_mut().unwrap();
    let mut z = 0x5eed_u64;
    let mut unit = || {
        z = z
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((z >> 33) % 200_000) as f64 / 1000.0 - 100.0
    };
    for i in 0..ROCKS {
        list.push(serde_json::json!({
            "id": 100 + i,
            "name": format!("rock{i}"),
            "components": {"Position": {"x": unit(), "y": unit(), "z": unit()}}
        }));
    }
    scene.to_string()
}

fn make_with(text: &str, seed: u64) -> Result<Sim, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    Sim::with_modules(text, Some("big.scene.json"), seed, Arc::new(modules), root).map_err(|e| e.to_string())
}

fn run(text: &str, late_join_at: Option<u64>, loss: f64) -> SimulateReport {
    let opts = SimulateOptions {
        players: 2,
        host_plays: false,
        ticks: 600,
        seed: 4,
        link: LinkConditions {
            latency_ms: 75.0,
            jitter_ms: 10.0,
            loss,
            duplicate: 0.0,
        },
        hash_interval: 300,
        input_change: 0.05,
        late_join_at,
        rate_kbit: 5_000.0,
        ..SimulateOptions::default()
    };
    simulate(&opts, &|seed| make_with(text, seed)).unwrap()
}

#[test]
fn a_big_world_is_joined_in_paced_parts() {
    let text = big_scene();
    let joined = run(&text, Some(60), 0.05);
    assert!(joined.all_equal, "{joined:#?}");
    let packed = joined.snapshot_bytes.unwrap();
    let raw = joined.snapshot_unpacked_bytes.unwrap();
    let secs = joined.join_seconds.unwrap();
    let gap = joined.join_progress_gap_seconds.unwrap();
    println!(
        "snapshot {raw} bytes, {packed} packed; joined in {secs:.1} s, progress at least every {gap:.2} s; queue drops {}",
        joined.queue_drops
    );
    assert!(packed * 2 < raw, "compressed to less than half");
    assert!(secs < 20.0, "the join took {secs} s");
    assert!(gap <= 1.0, "{gap} s without progress");
    // The players already in: with no loss, so a frame lost three times (a resend, the same
    // with or without a join) does not hide what the join itself costs them.
    let (with_join, alone) = (run(&text, Some(60), 0.0), run(&text, None, 0.0));
    assert!(with_join.all_equal);
    for (with, without) in with_join.peers.iter().zip(&alone.peers) {
        println!(
            "slot {}: behind at most {} with the join, {} without",
            with.slot, with.max_behind, without.max_behind
        );
        assert!(
            with.max_behind <= without.max_behind + 2,
            "slot {} fell behind during the join",
            with.slot
        );
    }
}

#[test]
fn a_packed_snapshot_restores_and_a_bomb_is_refused() {
    let mut a = make_with(&big_scene(), 1).unwrap();
    for _ in 0..10 {
        a.step();
    }
    let registry = engine_core::module::registry_with(a.modules());
    let packed = pack_snapshot(a.capture_state(), &registry);
    let raw = encode_snapshot(&mut a);
    assert!(packed.starts_with(PACKED_MAGIC));
    let mut b = make_with(&big_scene(), 9).unwrap();
    assert!(restore_snapshot(&mut b, &packed));
    assert_eq!(
        b.state_hash(),
        a.state_hash(),
        "packed and restored is the same state"
    );
    let mut c = make_with(&big_scene(), 9).unwrap();
    assert!(restore_snapshot(&mut c, &raw), "unpacked bytes still read");
    // A packed snapshot that says it unpacks past the limit, or past what it says.
    let mut bomb = PACKED_MAGIC.to_vec();
    bomb.extend_from_slice(&(MAX_UNPACKED as u64 + 1).to_le_bytes());
    bomb.extend_from_slice(&packed[16..]);
    assert!(!restore_snapshot(&mut c, &bomb));
    let mut short = PACKED_MAGIC.to_vec();
    short.extend_from_slice(&100u64.to_le_bytes());
    short.extend_from_slice(&packed[16..]);
    assert!(
        !restore_snapshot(&mut c, &short),
        "inflates past the size it says"
    );
    assert!(
        !restore_snapshot(&mut c, &packed[..packed.len() / 2]),
        "cut short"
    );
}
