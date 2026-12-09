//! Long replays (decision 0578, package NET-10): a one-hour recording keeps a snapshot a
//! minute, and `replay_seek` reaches a tick near its end from the newest snapshot before it,
//! fast and to the pinned hash. Snapshot folders stay inside their bounds, thinning the
//! oldest first, and a damaged snapshot is passed over, not trusted.

#![cfg(feature = "save")]

use engine_agent::Agent;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input}: {}", serde_json::to_string(&e).unwrap()))
}

fn examples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples")
}

fn scratch(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("sproutyard-seek-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// One hour at 60 ticks a second.
const HOUR: u64 = 216_000;
/// The tick the test seeks to, near the end, and the world's hash there.
const NEAR_END: u64 = 215_990;
const NEAR_END_HASH: &str = "7666cd69358cb83fa8acb1ed779774362ff3923682073119bfa822e26ae2e4cd";
/// Most wall time a seek near the end may take in a debug build (a release build takes a
/// fraction of it); stepping from tick 0 takes minutes.
const SEEK_LIMIT_MS: f64 = 10_000.0;

/// The playground's player walking and jumping all hour: its key pattern again every 900
/// ticks.
fn hour_of_input(dir: &Path) -> PathBuf {
    let pattern: [(u64, &str, u8); 12] = [
        (30, "KeyD", 1),
        (150, "Space", 1),
        (156, "Space", 0),
        (220, "KeyD", 0),
        (260, "KeyA", 1),
        (300, "Space", 1),
        (306, "Space", 0),
        (400, "KeyA", 0),
        (450, "KeyD", 1),
        (560, "Space", 1),
        (566, "Space", 0),
        (700, "KeyD", 0),
    ];
    let mut events = Vec::new();
    for round in 0..HOUR / 900 {
        for (t, key, v) in pattern {
            events.push(json!({ "tick": round * 900 + t, "input": format!("key:{key}"), "value": v }));
        }
    }
    let file = dir.join("hour.inputs.json");
    let v = json!({ "format": "marionette.input-events", "version": 1, "events": events });
    std::fs::write(&file, v.to_string()).unwrap();
    file
}

#[test]
fn an_hour_long_replay_seeks_near_its_end_fast_and_to_the_pinned_hash() {
    let dir = scratch("hour");
    let file = dir.join("hour.replay.json");
    let input = hour_of_input(&dir);
    let mut agent = Agent::new(examples(), false);
    let rec = call(
        &mut agent,
        "replay_record",
        json!({ "scene": "playground2d.scene.json", "seed": 3, "ticks": HOUR,
                "input": s(&input), "path": s(&file), "snapshot_every": 3600 }),
    );
    assert_eq!(rec["snapshots"], 60, "{rec}");
    let folder = dir.join("hour.replay.snapshots");
    let index: Value =
        serde_json::from_str(&std::fs::read_to_string(folder.join("index.json")).unwrap()).unwrap();
    assert_eq!(index["entries"].as_array().unwrap().len(), 60);
    assert_eq!(index["replay_hash"], rec["state_hash"]);

    let near = call(
        &mut agent,
        "replay_seek",
        json!({ "path": s(&file), "tick": NEAR_END }),
    );
    println!("seek near the end: {near}");
    assert_eq!(near["from_tick"], 212_400, "{near}");
    assert_eq!(near["stepped"], NEAR_END - 212_400, "{near}");
    assert!(near["notes"].as_array().unwrap().is_empty(), "{near}");
    assert_eq!(near["state_hash"], NEAR_END_HASH, "{near}");
    let ms = near["ms"].as_f64().unwrap();
    assert!(ms < SEEK_LIMIT_MS, "seek took {ms} ms");

    // The end is the recorded hash; one tick back is the tick before it.
    let end = call(
        &mut agent,
        "replay_seek",
        json!({ "path": s(&file), "tick": HOUR }),
    );
    assert_eq!(end["state_hash"], rec["state_hash"], "{end}");
    assert_eq!(end["from_tick"], HOUR, "{end}");
    assert_eq!(end["stepped"], 0, "{end}");
    let back = call(
        &mut agent,
        "replay_seek",
        json!({ "path": s(&file), "tick": NEAR_END - 1 }),
    );
    assert_ne!(back["state_hash"], near["state_hash"], "{back}");

    // Kept as a session, one step forward reaches the same hash as seeking there.
    let kept = call(
        &mut agent,
        "replay_seek",
        json!({ "path": s(&file), "tick": NEAR_END - 1, "keep": true }),
    );
    let session = kept["session"].as_str().unwrap().to_string();
    let stepped = call(
        &mut agent,
        "session_step",
        json!({ "session": session, "ticks": 1 }),
    );
    assert_eq!(stepped["state_hash"], near["state_hash"], "{stepped}");

    // A damaged snapshot is passed over for the one before it, with a note.
    let newest = folder.join("t000000212400.msave");
    let mut bytes = std::fs::read(&newest).unwrap();
    let mid = bytes.len() / 2;
    bytes[mid] ^= 0x55;
    std::fs::write(&newest, bytes).unwrap();
    let again = call(
        &mut agent,
        "replay_seek",
        json!({ "path": s(&file), "tick": NEAR_END }),
    );
    assert_eq!(again["from_tick"], 208_800, "{again}");
    assert_eq!(again["state_hash"], NEAR_END_HASH, "{again}");
    assert_eq!(again["notes"].as_array().unwrap().len(), 1, "{again}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn snapshot_folders_stay_inside_their_bounds_thinning_the_oldest() {
    let dir = scratch("bounds");
    let file = dir.join("run.replay.json");
    let mut agent = Agent::new(examples(), false);
    let rec = call(
        &mut agent,
        "replay_record",
        json!({ "scene": "playground2d.scene.json", "seed": 3, "ticks": 2000,
                "input": "playground2d.inputs.json", "path": s(&file),
                "snapshot_every": 100, "snapshot_max": 6 }),
    );
    assert_eq!(rec["snapshots"], 6, "{rec}");
    let folder = dir.join("run.replay.snapshots");
    let index: Value =
        serde_json::from_str(&std::fs::read_to_string(folder.join("index.json")).unwrap()).unwrap();
    let ticks: Vec<u64> = index["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["tick"].as_u64().unwrap())
        .collect();
    // The newest stays and the gaps grow towards the start.
    assert_eq!(*ticks.last().unwrap(), 2000, "{ticks:?}");
    let gaps: Vec<u64> = ticks.windows(2).map(|w| w[1] - w[0]).collect();
    assert!(gaps.windows(2).all(|g| g[0] >= g[1]), "{ticks:?}");
    let files = std::fs::read_dir(&folder).unwrap().count();
    assert_eq!(files, 7, "six snapshots and the index");

    // A byte bound of one snapshot keeps exactly the newest.
    let one = std::fs::metadata(folder.join(format!("t{:012}.msave", 2000)))
        .unwrap()
        .len();
    let rec = call(
        &mut agent,
        "replay_record",
        json!({ "scene": "playground2d.scene.json", "seed": 3, "ticks": 2000,
                "input": "playground2d.inputs.json", "path": s(&file),
                "snapshot_every": 100, "snapshot_bytes": one + one / 2 }),
    );
    assert_eq!(rec["snapshots"], 1, "{rec}");
    assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);

    // Every tick a seek reaches is the tick a plain replay reaches.
    for tick in [0, 1, 650, 1999, 2000] {
        let a = call(
            &mut agent,
            "replay_seek",
            json!({ "path": s(&file), "tick": tick }),
        );
        assert_eq!(a["tick"], tick);
        if tick == 2000 {
            assert_eq!(a["state_hash"], rec["state_hash"], "{a}");
        }
    }
    // Past the end is refused.
    let past = agent.call("replay_seek", json!({ "path": s(&file), "tick": 2001 }));
    assert!(past.is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_seek_from_a_snapshot_equals_a_seek_from_the_start() {
    let dir = scratch("equal");
    let file = dir.join("run.replay.json");
    let plain = dir.join("plain.replay.json");
    let mut agent = Agent::new(examples(), false);
    for (path, every) in [(&file, Some(250)), (&plain, None)] {
        let mut input = json!({ "scene": "playground2d.scene.json", "seed": 3, "ticks": 1200,
                                "input": "playground2d.inputs.json", "path": s(path) });
        if let Some(e) = every {
            input["snapshot_every"] = json!(e);
        }
        call(&mut agent, "replay_record", input);
    }
    for tick in [249, 250, 251, 777, 1000, 1199] {
        let fast = call(
            &mut agent,
            "replay_seek",
            json!({ "path": s(&file), "tick": tick }),
        );
        let slow = call(
            &mut agent,
            "replay_seek",
            json!({ "path": s(&plain), "tick": tick }),
        );
        assert_eq!(slow["from_tick"], 0);
        assert_eq!(
            fast["state_hash"], slow["state_hash"],
            "tick {tick}: {fast} {slow}"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}
