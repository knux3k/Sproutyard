//! Replay files and ghost tracks (decision 0573, package NET-6).

use engine_agent::Agent;
use engine_core::builtin::Position;
use engine_core::scene::SceneId;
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
    let d = std::env::temp_dir().join(format!("sproutyard-replay-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn s(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn record_playground(agent: &mut Agent, file: &Path) -> Value {
    call(
        agent,
        "replay_record",
        json!({ "scene": "playground2d.scene.json", "seed": 3, "ticks": 400,
                "input": "playground2d.inputs.json", "path": s(file) }),
    )
}

#[test]
fn a_recorded_run_replays_to_the_same_hash() {
    let dir = scratch("same");
    let file = dir.join("run.replay.json");
    let mut agent = Agent::new(examples(), false);
    let rec = record_playground(&mut agent, &file);
    assert!(rec["events"].as_u64().unwrap() > 4, "{rec}");
    let v = call(&mut agent, "replay_play", json!({ "path": s(&file) }));
    assert_eq!(v["verified"], true, "{v}");
    assert_eq!(v["state_hash"], rec["state_hash"]);
    assert_eq!(v["tick"], 400);
    assert!(v["notes"].as_array().unwrap().is_empty(), "{v}");
    // The file is small: scene, seed, versions, events, one hash.
    assert!(std::fs::metadata(&file).unwrap().len() < 4096);
    // Playing again gives the same answer.
    assert_eq!(call(&mut agent, "replay_play", json!({ "path": s(&file) })), v);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_replay_that_no_longer_matches_says_so() {
    let dir = scratch("mismatch");
    let file = dir.join("run.replay.json");
    let mut agent = Agent::new(examples(), false);
    record_playground(&mut agent, &file);
    let text = std::fs::read_to_string(&file).unwrap();
    let edit = |f: &dyn Fn(&mut Value)| {
        let mut v: Value = serde_json::from_str(&text).unwrap();
        f(&mut v);
        let p = dir.join("edited.replay.json");
        std::fs::write(&p, v.to_string()).unwrap();
        p
    };
    // Another input, another seed, another engine version: not the same run.
    let cases: [(&str, PathBuf); 3] = [
        (
            "input",
            edit(&|v| v["inputs"][1]["tick"] = json!(v["inputs"][1]["tick"].as_u64().unwrap() + 40)),
        ),
        ("seed", edit(&|v| v["seed"] = json!(99))),
        ("hash", edit(&|v| v["state_hash"] = json!("0".repeat(64)))),
    ];
    for (what, p) in cases {
        let v = call(&mut agent, "replay_play", json!({ "path": s(&p) }));
        assert_eq!(v["verified"], false, "{what}: {v}");
    }
    let p = edit(&|v| v["engine_version"] = json!("0.0.1"));
    let v = call(&mut agent, "replay_play", json!({ "path": s(&p) }));
    assert!(v["notes"][0].as_str().unwrap().contains("0.0.1"), "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn bad_replay_files_are_refused_with_a_code() {
    let dir = scratch("bad");
    let mut agent = Agent::new(examples(), false);
    let write = |name: &str, text: String| {
        let p = dir.join(name);
        std::fs::write(&p, text).unwrap();
        s(&p)
    };
    let too_many = {
        let events: Vec<Value> = (0..400_001)
            .map(|i| json!({ "tick": i, "action": "a", "value": 1.0 }))
            .collect();
        json!({ "format": "sproutyard.replay", "version": 1, "engine_version": "x", "content": "scene:0",
                "scene": "drift.scene.json", "seed": 0, "ticks": 1, "state_hash": "0", "inputs": events })
        .to_string()
    };
    for (name, text, code) in [
        ("garbage.json", "not json {".to_string(), "replay.file"),
        (
            "other.json",
            json!({ "format": "other", "version": 1 }).to_string(),
            "replay.file",
        ),
        ("many.json", too_many, "replay.limit"),
    ] {
        let e = agent
            .call("replay_play", json!({ "path": write(name, text) }))
            .unwrap_err();
        let text = serde_json::to_string(&e).unwrap();
        assert!(text.contains(code), "{name}: {text}");
    }
    let e = agent
        .call("replay_play", json!({ "path": s(&dir.join("missing.json")) }))
        .unwrap_err();
    assert!(serde_json::to_string(&e).unwrap().contains("replay.file"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// The position of the entity with scene id `id`, after the ticks stepped so far.
fn position(agent: &mut Agent, session: &str, id: u64) -> [f32; 3] {
    let sim = agent.session_sim(session).unwrap();
    let mut q = sim.world.query::<(&SceneId, &Position)>();
    let (_, p) = q.iter(&sim.world).find(|(i, _)| i.0 == id).unwrap();
    [p.x, p.y, p.z]
}

fn lap(agent: &mut Agent, scene: &str, seed: u64, watch: u64) -> (String, Vec<[f32; 3]>) {
    let started = call(agent, "session_start", json!({ "scene": scene, "seed": seed }));
    let session = started["session"].as_str().unwrap().to_string();
    let mut seen = Vec::new();
    for _ in 0..600 {
        call(agent, "session_step", json!({ "session": session, "ticks": 1 }));
        seen.push(position(agent, &session, watch));
    }
    (session, seen)
}

#[test]
fn a_ghost_follows_a_recorded_lap_within_a_millimetre() {
    let dir = scratch("ghost");
    std::fs::copy(
        examples().join("ghost-lap.scene.json"),
        dir.join("lap.scene.json"),
    )
    .unwrap();
    let mut agent = Agent::new(&dir, false);
    // Lap one: the racer wanders (seed 7); its placement is kept per tick and saved.
    let (session, first) = lap(&mut agent, "lap.scene.json", 7, 1);
    let saved = call(
        &mut agent,
        "ghost_save",
        json!({ "session": session, "entity": 1 }),
    );
    assert_eq!(saved["frames"], 600, "{saved}");
    assert_eq!(saved["bytes"], 12 + 600 * 20);
    let check = call(&mut agent, "ghost_check", json!({ "file": "ghost-lap.ghost" }));
    assert_eq!(check["frames"], 600);
    assert!((check["seconds"].as_f64().unwrap() - 10.0).abs() < 1e-9);
    // Lap two: another seed, so the racer goes elsewhere, while the ghost replays lap one.
    let (session2, ghost) = lap(&mut agent, "lap.scene.json", 8, 2);
    let mut worst = 0.0f32;
    for (a, b) in first.iter().zip(&ghost) {
        for k in 0..3 {
            worst = worst.max((a[k] - b[k]).abs());
        }
    }
    assert!(worst <= 0.001, "the ghost is {worst} m from the recorded lap");
    let racer2 = position(&mut agent, &session2, 1);
    assert_ne!(racer2, first[599], "the second lap was not the first");
    // The ghost ended: an event says so, and it stays where the lap ended.
    let events = call(
        &mut agent,
        "observe_events",
        json!({ "session": session2, "kind": "ghost_done" }),
    );
    assert!(events.to_string().contains("ghost_done"), "{events}");
    // Playback is simulation state: two runs with the same track hash the same.
    let a = call(
        &mut agent,
        "scene_run",
        json!({ "scene": "lap.scene.json", "ticks": 650, "seed": 5 }),
    );
    let b = call(
        &mut agent,
        "scene_run",
        json!({ "scene": "lap.scene.json", "ticks": 650, "seed": 5 }),
    );
    assert_eq!(a["state_hash"], b["state_hash"]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_missing_or_damaged_track_is_one_event_and_the_world_runs() {
    let dir = scratch("damaged");
    std::fs::copy(
        examples().join("ghost-lap.scene.json"),
        dir.join("lap.scene.json"),
    )
    .unwrap();
    std::fs::write(dir.join("ghost-lap.ghost"), b"SGHOST01 damaged").unwrap();
    let mut agent = Agent::new(&dir, false);
    let started = call(
        &mut agent,
        "session_start",
        json!({ "scene": "lap.scene.json", "seed": 1 }),
    );
    let session = started["session"].as_str().unwrap().to_string();
    call(
        &mut agent,
        "session_step",
        json!({ "session": session, "ticks": 30 }),
    );
    let events = call(
        &mut agent,
        "observe_events",
        json!({ "session": session, "kind": "ghost_failed" }),
    );
    let n = events.to_string().matches("ghost.file").count();
    assert_eq!(n, 1, "one event, not one per tick: {events}");
    let bad = agent
        .call("ghost_check", json!({ "file": "ghost-lap.ghost" }))
        .unwrap_err();
    assert!(serde_json::to_string(&bad).unwrap().contains("ghost.file"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// `examples/ghost-lap.ghost` is what the racer of `ghost-lap.scene.json` records with seed 1
/// (so the example's ghost has a lap to follow). Set `SPROUTYARD_BLESS=1` to write it again.
#[test]
fn the_committed_track_is_what_seed_one_records() {
    let dir = scratch("committed");
    std::fs::copy(
        examples().join("ghost-lap.scene.json"),
        dir.join("lap.scene.json"),
    )
    .unwrap();
    let mut agent = Agent::new(&dir, false);
    let started = call(
        &mut agent,
        "session_start",
        json!({ "scene": "lap.scene.json", "seed": 1 }),
    );
    let session = started["session"].as_str().unwrap().to_string();
    call(
        &mut agent,
        "session_step",
        json!({ "session": session, "ticks": 600 }),
    );
    call(
        &mut agent,
        "ghost_save",
        json!({ "session": session, "entity": 1 }),
    );
    let made = std::fs::read(dir.join("ghost-lap.ghost")).unwrap();
    let committed = examples().join("ghost-lap.ghost");
    if std::env::var_os("SPROUTYARD_BLESS").is_some() {
        std::fs::write(&committed, &made).unwrap();
    }
    assert_eq!(
        std::fs::read(&committed).unwrap(),
        made,
        "run with SPROUTYARD_BLESS=1 to write it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A run with no input at all (the drift scene) replays to its pinned hash.
#[test]
fn a_run_without_input_replays_to_the_pinned_drift_hash() {
    let dir = scratch("noinput");
    let file = dir.join("drift.replay.json");
    let mut agent = Agent::new(examples(), false);
    let rec = call(
        &mut agent,
        "replay_record",
        json!({ "scene": "drift.scene.json", "seed": 1, "ticks": 1000, "path": s(&file) }),
    );
    assert_eq!(rec["events"], 0);
    assert_eq!(
        rec["state_hash"],
        "7441258fdf64141911d44e0608c48498897564168684fdd86cd244e149926558"
    );
    let v = call(&mut agent, "replay_play", json!({ "path": s(&file) }));
    assert_eq!(v["verified"], true, "{v}");
    let _ = std::fs::remove_dir_all(&dir);
}
