//! NET-19 (decision 0814): a dedicated server keeps its world. It saves while it runs and on
//! stopping, starts again from its save with nobody in the world, goes on to the same hash as
//! one unbroken run, takes a player into the loaded world, and a kill in the middle of a save
//! leaves a save that loads. Separate processes with real UDP sockets on 127.0.0.1.
#![cfg(unix)]

use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SCENE: &str = "examples/coop.scene.json";
/// An hour of game time at 60 ticks a second.
const HOUR: u64 = 216_000;

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn free_port() -> u16 {
    let s = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    s.local_addr().unwrap().port()
}

fn start(args: &[&str]) -> Child {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sproutyard"));
    cmd.arg("--project")
        .arg(repo())
        .arg("--json")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    engine_host::spawn(cmd).unwrap_or_else(|e| panic!("start {args:?}: {e}"))
}

/// Waits for the exit and returns the last line of stdout (the report).
fn finish(mut child: Child, name: &str, secs: u64) -> Value {
    let deadline = Instant::now() + Duration::from_secs(secs);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                panic!("{name} did not finish in time");
            }
        }
    }
    let (mut out, mut err) = (String::new(), String::new());
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    let last = out
        .lines()
        .last()
        .unwrap_or_else(|| panic!("{name} printed nothing; stderr: {err}"));
    serde_json::from_str(last).unwrap_or_else(|e| panic!("{name}: {e}\n{out}\n{err}"))
}

fn signal(child: &Child, sig: &str) {
    let ok = Command::new("kill")
        .args([sig, &child.id().to_string()])
        .status()
        .unwrap();
    assert!(ok.success());
}

/// A server config: no players awaited, ticks as fast as the loop goes, saves in `saves`.
fn server(dir: &Path, name: &str, extra: Value) -> (Child, String) {
    let addr = format!("127.0.0.1:{}", free_port());
    let mut c = json!({
        "scene": SCENE,
        "bind": addr,
        "players": 0,
        "tick_us": 1,
        "status_every_s": 0,
        "save_dir": dir.join("saves").display().to_string(),
    });
    for (k, v) in extra.as_object().unwrap() {
        if !v.is_null() {
            c[k] = v.clone();
        }
    }
    let path = dir.join(format!("{name}.json"));
    std::fs::write(&path, c.to_string()).unwrap();
    (start(&["serve", &path.display().to_string()]), addr)
}

#[test]
fn a_server_goes_on_from_its_save_as_if_it_never_stopped() {
    let dir = engine_host::temp_dir("serve-saves").unwrap();
    // 1. Run until SIGTERM, saving every second; the stop saves the last tick.
    let (a, _) = server(dir.path(), "a", json!({"save_every_s": 1}));
    std::thread::sleep(Duration::from_millis(2500));
    signal(&a, "-TERM");
    let a = finish(a, "first run", 60);
    eprintln!("first run: {a}");
    assert_eq!(a["stopped_by"], "signal", "{a}");
    let stopped = a["final_tick"].as_u64().unwrap();
    assert!(stopped > 1000, "{a}");
    let saves = &a["saves"];
    assert_eq!(saves["error"], Value::Null, "{a}");
    assert!(
        saves["saves"].as_u64().unwrap() >= 2,
        "a timed save and the stop's: {a}"
    );
    assert_eq!(
        saves["last"]["tick"], stopped,
        "the stop saved the last tick: {a}"
    );

    // 2. Start from that save with nobody in the world, run an hour of game time.
    let (b, _) = server(
        dir.path(),
        "b",
        json!({"load": "world", "max_ticks": HOUR, "save_every_s": 0}),
    );
    let b = finish(b, "second run", 600);
    eprintln!("second run: {b}");
    assert_eq!(b["loaded"]["tick"], stopped, "{b}");
    assert_eq!(b["loaded"]["exact"], true, "{b}");
    assert_eq!(b["final_tick"], stopped + HOUR, "{b}");

    // 3. One unbroken run of the same length ends on the same hash.
    let (c, _) = server(
        dir.path(),
        "c",
        json!({"max_ticks": stopped + HOUR, "save_dir": dir.path().join("other").display().to_string()}),
    );
    let c = finish(c, "unbroken run", 900);
    assert_eq!(c["final_tick"], b["final_tick"], "{c}");
    assert_eq!(
        c["final_hash"], b["final_hash"],
        "a stop and a start change nothing: {b} vs {c}"
    );

    // 4. The same file opens in single player to the state the server starts from: loaded,
    // emptied of players, the same hash.
    let agent = engine_agent::Agent::new(repo(), true);
    let mut sim = agent.load_sim(SCENE, 1).unwrap();
    let store = engine_save::SaveStore::open(dir.path().join("saves")).unwrap();
    let loaded = engine_save::load(&mut sim, &store, "world").unwrap();
    engine_net::sim::forget_players(&mut sim.world);
    assert_eq!(loaded.tick, stopped + HOUR);
    let single = sim.state_hash();

    // 5. A player joins the kept world and ends on the server's hash.
    let (d, addr) = server(
        dir.path(),
        "d",
        json!({"load": "world", "players": 1, "max_ticks": 600, "tick_us": 2000, "save_every_s": 0}),
    );
    let at = stopped + HOUR;
    let p = start(&[
        "netplay",
        "join",
        SCENE,
        "--host",
        &addr,
        "--ticks",
        &(at + 600).to_string(),
        "--tick-us",
        "2000",
    ]);
    let p = finish(p, "player", 120);
    let d = finish(d, "third run", 120);
    eprintln!("third run: {d}\nplayer: {p}");
    assert_eq!(d["loaded"]["tick"], at, "{d}");
    assert_eq!(
        d["loaded"]["hash"],
        single.as_str(),
        "single player and the server start alike: {d}"
    );
    assert_eq!(d["players_joined"], 1, "{d}");
    assert_eq!(d["desyncs"], 0, "{d}");
    assert_eq!(p["final_tick"], at + 600, "{p}");
    assert_eq!(p["final_hash"], d["final_hash"], "{p} vs {d}");
}

/// A server saving twenty times a second is killed (SIGKILL, no clean stop) at five points;
/// each time the next start loads what was left, from the slot or its backup.
#[test]
fn a_kill_while_saving_leaves_a_save_that_loads() {
    let dir = engine_host::temp_dir("serve-saves-kill").unwrap();
    let mut last_tick = 0;
    for (round, wait_ms) in [400u64, 730, 515, 860, 655].into_iter().enumerate() {
        let load = if round == 0 { json!(null) } else { json!("world") };
        let (s, _) = server(
            dir.path(),
            &format!("kill{round}"),
            json!({"load": load, "save_every_s": 0.05}),
        );
        // The kill lands while saves are being made: wait for the first, then a while more.
        let store = engine_save::SaveStore::open(dir.path().join("saves")).unwrap();
        let since = Instant::now();
        while round == 0 && !store.path("world").exists() {
            assert!(since.elapsed() < Duration::from_secs(60), "no save was written");
            std::thread::sleep(Duration::from_millis(10));
        }
        std::thread::sleep(Duration::from_millis(wait_ms));
        signal(&s, "-KILL");
        let _ = finish_killed(s);
        // What the kill left loads in single player and moved on from the last round.
        let agent = engine_agent::Agent::new(repo(), true);
        let mut sim = agent.load_sim(SCENE, 1).unwrap();
        let store = engine_save::SaveStore::open(dir.path().join("saves")).unwrap();
        let loaded = engine_save::load(&mut sim, &store, "world")
            .unwrap_or_else(|e| panic!("round {round}: the save left by a kill loads: {e}"));
        assert!(
            loaded.tick >= last_tick,
            "round {round}: {} after {last_tick}",
            loaded.tick
        );
        last_tick = loaded.tick;
    }
    assert!(last_tick > 0);
    // And a server goes on from it.
    let (s, _) = server(dir.path(), "after", json!({"load": "world", "max_ticks": 60}));
    let s = finish(s, "after the kills", 60);
    assert_eq!(s["final_tick"], last_tick + 60, "{s}");
}

/// Reaps a killed child (its output is not a report).
fn finish_killed(mut child: Child) -> std::process::ExitStatus {
    child.wait().unwrap()
}
