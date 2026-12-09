//! Co-op networking proofs through the operation table (decisions 0210 to 0213), on
//! `examples/coop.scene.json` (each player's entity reads `p<slot>.*` actions).

use engine_agent::Agent;
use engine_net::{Frame, LockstepConfig, PeerId, RosterEvent, apply_frame};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const SCENE: &str = "examples/coop.scene.json";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn agent() -> Agent {
    Agent::new(repo(), true)
}

fn call(agent: &mut Agent, op: &str, input: Value) -> Value {
    agent
        .call(op, input.clone())
        .unwrap_or_else(|e| panic!("{op} {input} failed: {e}"))
}

#[test]
fn four_players_late_join_and_bad_network_end_equal() {
    let mut a = agent();
    let r = call(
        &mut a,
        "net_simulate",
        json!({"scene": SCENE, "players": 4, "ticks": 600, "late_join_at": 200,
               "actions": ["jump", "move_x", "move_y"],
               "link": {"latency_ms": 80, "jitter_ms": 30, "loss": 0.1, "duplicate": 0.02}}),
    );
    assert_eq!(r["all_equal"], true, "{r}");
    assert_eq!(
        r["peers"].as_array().unwrap().len(),
        4,
        "three clients and the late joiner"
    );
    assert!(r["hash_checks"].as_u64().unwrap() >= 30);
    // Same request, same result (virtual time, seeded network).
    let again = call(
        &mut a,
        "net_simulate",
        json!({"scene": SCENE, "players": 4, "ticks": 600, "late_join_at": 200,
               "actions": ["jump", "move_x", "move_y"],
               "link": {"latency_ms": 80, "jitter_ms": 30, "loss": 0.1, "duplicate": 0.02}}),
    );
    assert_eq!(r, again);
}

#[test]
fn frames_drive_the_named_players_only() {
    let a = agent();
    let mut sim = a.load_sim(SCENE, 1).unwrap();
    let cfg = LockstepConfig {
        actions: vec!["jump".into(), "move_x".into(), "move_y".into()],
        ..LockstepConfig::default()
    };
    for t in 0..60 {
        let mut f = Frame {
            tick: t,
            ..Frame::default()
        };
        if t == 0 {
            f.roster = vec![
                RosterEvent::Join {
                    slot: 0,
                    peer: PeerId(1),
                },
                RosterEvent::Join {
                    slot: 1,
                    peer: PeerId(2),
                },
            ];
            f.inputs = vec![(1, 1, 1.0)]; // player 1 holds move_x right
        }
        apply_frame(&mut sim, &cfg, &f).unwrap();
        sim.step();
    }
    let scene: Value = serde_json::from_str(&sim.snapshot().to_text()).unwrap();
    let x = |name: &str| {
        scene["entities"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["name"] == name)
            .unwrap()["components"]["Position"]["x"]
            .as_f64()
            .unwrap()
    };
    assert_eq!(x("player-0"), -3.0, "player 0 did not move");
    assert!(
        (x("player-1") - (-1.0 + 3.0)).abs() < 0.1,
        "player 1 moved about 3 m in a second"
    );
    assert_eq!(x("player-2"), 1.0, "slot 2 is not in the session");
}

#[test]
fn achievements_file_is_checked() {
    let mut a = agent();
    let r = call(
        &mut a,
        "achievements_check",
        json!({"file": "examples/coop.achievements.json"}),
    );
    assert_eq!(
        r["achievements"],
        json!(["FIRST_JUMP", "JUMPS_100", "FULL_HOUSE"])
    );
    assert_eq!(r["stat_driven"], 1);
    let e = a
        .call("achievements_check", json!({"file": SCENE}))
        .unwrap_err()
        .to_string();
    assert!(e.contains("platform.definitions"), "{e}");
}

/// One `sproutyard netplay` process, started through `engine_host::spawn` (dies with the
/// test), its one-line JSON report read once it exits.
struct Peer {
    name: &'static str,
    child: std::process::Child,
}

fn peer(name: &'static str, args: &[String]) -> Peer {
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_sproutyard"));
    cmd.arg("--project")
        .arg(repo())
        .arg("--json")
        .arg("netplay")
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let child = engine_host::spawn(cmd).unwrap_or_else(|e| panic!("start {name}: {e}"));
    Peer { name, child }
}

impl Peer {
    /// Waits for the exit (at most until `deadline`) and returns the report.
    fn report(mut self, deadline: std::time::Instant) -> Value {
        use std::io::Read;
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(50))
                }
                _ => {
                    let _ = self.child.kill();
                    panic!("{} did not finish in time", self.name);
                }
            }
        }
        let mut out = String::new();
        let mut err = String::new();
        self.child
            .stdout
            .take()
            .unwrap()
            .read_to_string(&mut out)
            .unwrap();
        self.child
            .stderr
            .take()
            .unwrap()
            .read_to_string(&mut err)
            .unwrap();
        assert!(out.len() < 16 * 1024, "{}: report is bounded", self.name);
        assert!(err.len() < 16 * 1024, "{}: stderr is bounded", self.name);
        let v: Value = serde_json::from_str(out.trim())
            .unwrap_or_else(|e| panic!("{}: {e}\nstdout: {out}\nstderr: {err}", self.name));
        assert_eq!(v["ok"], true, "{}: {v}\nstderr: {err}", self.name);
        v
    }
}

/// NET-1 (decision 0565): a host and two clients as separate processes over real UDP on
/// 127.0.0.1, each socket behind 150 ms delay, 20 ms jitter, 5% loss and 1% duplicates. Ten
/// minutes of game time (36,000 ticks, played at 1.5 ms a tick), a third client joining by
/// snapshot about a third of the way in, the second client vanishing without a word half way.
/// Every peer still playing ends with the host's hash. `SPROUTYARD_NETPLAY_MINUTES` sets a
/// longer game for the nightly run.
#[test]
fn two_processes_real_sockets_bad_network() {
    let minutes: u64 = std::env::var("SPROUTYARD_NETPLAY_MINUTES")
        .ok()
        .and_then(|m| m.parse().ok())
        .unwrap_or(10);
    let ticks = minutes * 3600;
    let tick_us = 1500u64;
    let dir = engine_host::temp_dir("netplay-e2e").unwrap();
    let addr_file = dir.path().join("host.addr");
    let ticks_s = ticks.to_string();
    let vanish = (ticks / 2).to_string();
    let tick_us_s = tick_us.to_string();
    let link = [
        "--ticks",
        &ticks_s,
        "--tick-us",
        &tick_us_s,
        "--latency-ms",
        "150",
        "--jitter-ms",
        "20",
        "--loss",
        "0.05",
        "--duplicate",
        "0.01",
    ];
    let with =
        |head: &[&str]| -> Vec<String> { head.iter().chain(link.iter()).map(|s| s.to_string()).collect() };
    let host_args = with(&[
        "host",
        SCENE,
        "--wait-for",
        "2",
        "--addr-file",
        addr_file.to_str().unwrap(),
    ]);
    let host = peer("host", &host_args);
    let started = std::time::Instant::now();
    let addr = loop {
        if let Ok(a) = std::fs::read_to_string(&addr_file)
            && !a.is_empty()
        {
            break a;
        }
        assert!(started.elapsed().as_secs() < 60, "the host wrote no address");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let a = peer("client a", &with(&["join", SCENE, "--host", &addr]));
    let b = peer(
        "client b",
        &with(&["join", SCENE, "--host", &addr, "--vanish-at", &vanish]),
    );
    // The late joiner arrives about a third of the way in (the host plays in real time).
    std::thread::sleep(std::time::Duration::from_micros(ticks * tick_us / 3));
    let late = peer("late client", &with(&["join", SCENE, "--host", &addr]));

    // Twice the planned play time plus a minute for slow machines; every process also has
    // its own time-outs, so a hang here is a bug, not a slow runner.
    let deadline = started + std::time::Duration::from_micros(2 * ticks * tick_us + 60_000_000);
    let b = b.report(deadline);
    let a = a.report(deadline);
    let late = late.report(deadline);
    let host = host.report(deadline);
    eprintln!("host: {host}\na: {a}\nb: {b}\nlate: {late}");

    let end = ticks;
    assert_eq!(host["final_tick"], end);
    assert_eq!(host["desyncs"], 0, "{host}");
    assert_eq!(host["players_joined"], 3, "{host}");
    assert_eq!(host["players_left_at_end"], 0, "{host}");
    for c in [&a, &late] {
        assert_eq!(c["end"], "finished", "{c}");
        assert_eq!(c["final_tick"], end, "{c}");
        assert_eq!(c["final_hash"], host["final_hash"], "{c} vs {host}");
        assert!(c["hashes_sent"].as_u64().unwrap() > 0, "{c}");
        assert!(
            c["traffic"]["lost_on_purpose"].as_u64().unwrap() > 0,
            "the bad network was on: {c}"
        );
    }
    assert!(
        late["start_tick"].as_u64().unwrap() > end / 5,
        "the late client joined a running game: {late}"
    );
    assert_eq!(b["end"], "vanished", "{b}");
    assert_eq!(b["final_tick"].as_u64(), Some(end / 2), "{b}");
    // The host noticed the silence and freed the slot well before the end.
    let slot_b = &b["slot"];
    let gone_at = host["events"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| &e["gone"] == slot_b)
        .unwrap_or_else(|| panic!("host never noticed client b leave: {host}"))["tick"]
        .as_u64()
        .unwrap();
    assert!(
        gone_at > end / 2 && gone_at < end,
        "client b timed out after it vanished: {gone_at}"
    );
}
