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
        // `ok` is checked by the caller once every peer has reported: when one peer fails, the
        // others' reports (above all the host's) say why.
        if !err.is_empty() {
            eprintln!("{} stderr: {err}", self.name);
        }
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
    for (name, r) in [
        ("host", &host),
        ("client a", &a),
        ("client b", &b),
        ("late client", &late),
    ] {
        assert_eq!(r["ok"], true, "{name} failed; all four reports are printed above");
    }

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

/// NET-8 (decision 0575) through the files and the operation table: each peer of a session
/// loads the drift scene with its own seed, so they differ from the start; the bundles
/// go to a folder that keeps the newest 8 desyncs, and `desync_compare` reads two of them.
/// Needs the `netplay` feature for `engine_agent::netplay` (a build without it lists no such
/// module).
#[cfg(feature = "netplay")]
#[test]
fn desync_bundles_are_written_bounded_and_compared() {
    let mut a = agent();
    let engine = a.engine().clone();
    let scene = repo().join("examples/drift.scene.json");
    let opts = engine_net::SimulateOptions {
        players: 2,
        ticks: 120,
        hash_interval: 20,
        desync_reports: true,
        ..engine_net::SimulateOptions::default()
    };
    let make = |seed: u64, peer: usize| {
        engine
            .load_file(&scene, "drift.scene.json", seed + peer as u64)
            .map_err(|e| e.to_string())
    };
    let (r, bundles) = engine_net::simulate_each(&opts, &make).unwrap();
    assert!(r.desync_errors.is_empty(), "{:?}", r.desync_errors);
    assert_eq!(r.desync_reports.len(), 1, "one report, for the first desync");
    let d = &r.desync_reports[0];
    // The seeds differ, so the start itself differs: the report says so (the random
    // generator, the clock row) instead of naming a later tick.
    assert_eq!((d.last_equal_tick, d.first_tick, d.tick), (None, 0, 20), "{d:#?}");
    assert!(!d.same_start && d.first_types == ["<clock>"], "{d:#?}");
    assert!(d.per_type.contains_key("Position"), "{d:#?}");

    let tmp = engine_host::temp_dir("desync").unwrap();
    let dir = tmp.path().join("desyncs");
    // Ten writes of the same two bundles: ten folders made, the newest eight kept.
    let mut last = Vec::new();
    for _ in 0..10 {
        last = engine_agent::netplay::write_bundles(&dir, &bundles, engine_agent::netplay::KEEP_DESYNCS)
            .unwrap();
    }
    let mut folders: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    folders.sort();
    assert_eq!(folders.len(), 8, "{folders:?}");
    assert_eq!(folders[0], "desync-000002-t20");
    assert_eq!(last.len(), 2);
    let name = |p: &PathBuf| p.display().to_string();
    let c = call(
        &mut a,
        "desync_compare",
        json!({"a": name(&last[0]), "b": name(&last[1]), "limit": 3}),
    );
    assert_eq!(c["first_tick"], 0, "{c}");
    assert_eq!(c["tick"], 20);
    assert!(c["differences"].as_array().unwrap().len() <= 3);
    assert_eq!(c["same_inputs"], true);
    // Not a bundle: refused with a sentence, never a panic.
    let junk = tmp.path().join("junk.desync");
    std::fs::write(&junk, b"SYDESYNC\x02\x00\x07").unwrap();
    let e = a
        .call("desync_compare", json!({"a": name(&junk), "b": name(&last[1])}))
        .unwrap_err();
    assert!(e.to_string().contains("malformed"), "{e}");

    // Through `net_simulate`: every peer runs the same engine, so no desync and no report;
    // a read-only server refuses to write the folder.
    let ok = call(
        &mut a,
        "net_simulate",
        json!({"scene": SCENE, "ticks": 120, "desync_reports": true}),
    );
    assert_eq!(ok["all_equal"], true, "{ok}");
    assert!(ok.get("desync_reports").is_none());
    let refused = a
        .call(
            "net_simulate",
            json!({"scene": SCENE, "ticks": 60, "desync_dir": "desyncs"}),
        )
        .unwrap_err();
    assert!(refused.to_string().contains("read-only"), "{refused}");
}

/// SHP-7 (decision 0620): a host with a mod on refuses a client without it, by a message
/// that names the reason, and plays with a client that has the same mods.
#[test]
fn a_client_with_another_mod_set_is_refused() {
    let dir = engine_host::temp_dir("netplay-mods").unwrap();
    let settings = dir.path().join("settings.json");
    let body = json!({"format": "marionette.settings", "version": 1, "values": {"mods": ["night-garden"]}});
    std::fs::write(&settings, body.to_string()).unwrap();
    let settings = settings.to_str().unwrap().to_string();
    let addr_file = dir.path().join("host.addr");
    let scene = "examples/modded-lantern/scenes/main.scene.json";
    let short = ["--ticks", "120", "--tick-us", "1000"];
    let args =
        |head: &[&str]| -> Vec<String> { head.iter().chain(short.iter()).map(|s| s.to_string()).collect() };
    let host = peer(
        "host",
        &args(&[
            "host",
            scene,
            "--wait-for",
            "1",
            "--wait-s",
            "60",
            "--settings",
            &settings,
            "--addr-file",
            addr_file.to_str().unwrap(),
        ]),
    );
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
    let deadline = started + std::time::Duration::from_secs(120);
    let plain = peer("client without mods", &args(&["join", scene, "--host", &addr])).report(deadline);
    assert_eq!(plain["ok"], false, "{plain}");
    assert!(plain.to_string().contains("cli.netplay_refused"), "{plain}");
    assert!(plain.to_string().contains("another set of mods"), "{plain}");
    let same = peer(
        "client with the mod",
        &args(&["join", scene, "--host", &addr, "--settings", &settings]),
    )
    .report(deadline);
    let host = host.report(deadline);
    assert_eq!(same["ok"], true, "{same}\n{host}");
    assert_eq!(host["ok"], true, "{host}");
    assert_eq!(same["final_hash"], host["final_hash"], "{same} vs {host}");
}

/// NET-23 (decision 0819): a session whose game asks for four times normal speed plays 1,200
/// ticks in about five seconds, not twenty, in two processes that end on the same hash.
#[test]
fn a_session_runs_at_the_speed_its_game_asks() {
    let dir = engine_host::temp_dir("netplay-speed").unwrap();
    let mut scene: Value =
        serde_json::from_str(&std::fs::read_to_string(repo().join("examples/drift.scene.json")).unwrap())
            .unwrap();
    scene["resources"]["TimeControl"] = json!({"scale": 4.0, "paused": false, "paused_ticks": 0});
    let path = dir.path().join("fast.scene.json");
    std::fs::write(&path, scene.to_string()).unwrap();
    let scene = path.to_str().unwrap().to_string();
    let addr_file = dir.path().join("host.addr");
    let args = |head: &[&str]| -> Vec<String> {
        head.iter()
            .chain(["--ticks", "1200"].iter())
            .map(|s| s.to_string())
            .collect()
    };
    let host = peer(
        "host",
        &args(&[
            "host",
            &scene,
            "--wait-for",
            "1",
            "--addr-file",
            addr_file.to_str().unwrap(),
        ]),
    );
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
    let deadline = started + std::time::Duration::from_secs(120);
    let client = peer("client", &args(&["join", &scene, "--host", &addr])).report(deadline);
    let host = host.report(deadline);
    assert_eq!(client["ok"], true, "{client}\n{host}");
    assert_eq!(host["ok"], true, "{host}");
    assert_eq!(client["final_hash"], host["final_hash"], "{client} vs {host}");
    // 5 s of play; the wait for the player is not in it.
    let played = host["seconds"].as_f64().unwrap() - host["gather_seconds"].as_f64().unwrap();
    assert!((4.5..15.0).contains(&played), "{played} s: {host}");
}
