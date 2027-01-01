//! NET-5 (decision 0572): `sproutyard serve`, the dedicated server, as a separate process with
//! real UDP sockets on 127.0.0.1, played by two `netplay join` clients on `examples/coop`.

use serde_json::{Value, json};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

const SCENE: &str = "examples/coop.scene.json";

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// A UDP port that was free a moment ago (bind to port 0, read it, close it).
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

/// Waits for the exit and returns (status lines, final report) from stdout.
fn finish(mut child: Child, name: &str, secs: u64) -> (Vec<Value>, Value) {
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
    assert!(
        out.len() < 64 * 1024 && err.len() < 16 * 1024,
        "{name}: output is bounded"
    );
    let mut lines: Vec<Value> = out
        .lines()
        .map(|l| serde_json::from_str(l).unwrap_or_else(|e| panic!("{name}: {e}\n{out}\n{err}")))
        .collect();
    let report = lines
        .pop()
        .unwrap_or_else(|| panic!("{name} printed nothing; stderr: {err}"));
    (lines, report)
}

fn write_config(dir: &Path, config: Value) -> String {
    let path = dir.join("server.json");
    std::fs::write(&path, config.to_string()).unwrap();
    path.display().to_string()
}

fn client(addr: &str, ticks: u64, tick_us: u64) -> Child {
    start(&[
        "netplay",
        "join",
        SCENE,
        "--host",
        addr,
        "--ticks",
        &ticks.to_string(),
        "--tick-us",
        &tick_us.to_string(),
    ])
}

/// The server waits for two players, runs 600 ticks and leaves by itself once they have left;
/// both clients end with the server's hash. No player of its own, so no random input.
#[test]
fn server_runs_the_coop_scene_with_two_clients_and_exits() {
    let dir = engine_host::temp_dir("serve-e2e").unwrap();
    let addr = format!("127.0.0.1:{}", free_port());
    let config = write_config(
        dir.path(),
        json!({"scene": SCENE, "bind": addr, "players": 2, "max_ticks": 600, "tick_us": 2000}),
    );
    let server = start(&["serve", &config]);
    // The clients' hello is retried until the server's socket is open.
    let a = client(&addr, 600, 2000);
    let b = client(&addr, 600, 2000);
    let (_, a) = finish(a, "client a", 120);
    let (_, b) = finish(b, "client b", 120);
    let (_, s) = finish(server, "server", 120);
    eprintln!("server: {s}\na: {a}\nb: {b}");
    assert_eq!(s["ok"], true, "{s}");
    assert_eq!(
        (s["role"].as_str(), s["stopped_by"].as_str()),
        (Some("server"), Some("max_ticks"))
    );
    assert_eq!(s["final_tick"], 600);
    assert_eq!(s["players_joined"], 2, "{s}");
    assert_eq!(s["desyncs"], 0, "{s}");
    for c in [&a, &b] {
        assert_eq!(c["ok"], true, "{c}");
        assert_eq!(c["final_tick"], 600, "{c}");
        assert_eq!(c["final_hash"], s["final_hash"], "{c} vs {s}");
    }
}

/// A server with no `max_ticks` runs until SIGTERM, prints bounded status lines, and exits
/// cleanly with a report. Unix only: Windows has no SIGTERM to send from a test.
#[cfg(unix)]
#[test]
fn server_stops_cleanly_on_sigterm_and_prints_status_lines() {
    let dir = engine_host::temp_dir("serve-e2e-term").unwrap();
    let addr = format!("127.0.0.1:{}", free_port());
    let config = write_config(
        dir.path(),
        json!({"scene": SCENE, "bind": addr, "players": 1, "tick_us": 2000, "status_every_s": 1}),
    );
    let server = start(&["serve", &config]);
    let a = client(&addr, 300, 2000);
    let (_, a) = finish(a, "client", 120);
    assert_eq!(a["ok"], true, "{a}");
    // The server keeps serving after its player left; wait for two status lines, then stop it.
    std::thread::sleep(Duration::from_millis(2500));
    let kill = Command::new("kill")
        .args(["-TERM", &server.id().to_string()])
        .status()
        .unwrap();
    assert!(kill.success());
    let (status, s) = finish(server, "server", 30);
    assert_eq!(s["ok"], true, "{s}");
    assert_eq!(s["stopped_by"], "signal", "{s}");
    assert!(s["final_tick"].as_u64().unwrap() > 300, "{s}");
    assert!(
        (1..=4).contains(&status.len()),
        "one status line a second, about 3 s: {status:?}"
    );
    assert_eq!(status[0]["status"], "serving");
    assert!(status[0]["live_bytes"].as_u64().unwrap() > 0);
}

/// A config with a relay that has no address or a typo is refused with a sentence, never a half start.
#[test]
fn bad_config_is_refused() {
    let dir = engine_host::temp_dir("serve-e2e-bad").unwrap();
    for (config, word) in [
        (json!({"scene": SCENE, "relay": "no port"}), "relay"),
        (json!({"scene": SCENE, "prot": 1}), "unknown field"),
        (json!({"scene": SCENE, "players": 9}), "players"),
        (json!({"scene": "no/such.scene.json"}), "no/such"),
    ] {
        let path = write_config(dir.path(), config);
        let (_, r) = finish(start(&["serve", &path]), "refused", 30);
        assert_eq!(r["ok"], false, "{r}");
        assert!(r.to_string().contains(word), "{word}: {r}");
    }
}

/// A client over a bad link: 150 ms delay, 20 ms jitter, 5% loss, 1% duplicates on its socket.
fn bad_client(addr: &str, ticks: u64, tick_us: u64, extra: &[&str]) -> Child {
    let (ticks, tick_us) = (ticks.to_string(), tick_us.to_string());
    let mut args = vec![
        "netplay",
        "join",
        SCENE,
        "--host",
        addr,
        "--ticks",
        &ticks,
        "--tick-us",
        &tick_us,
        "--latency-ms",
        "150",
        "--jitter-ms",
        "20",
        "--loss",
        "0.05",
        "--duplicate",
        "0.01",
    ];
    args.extend_from_slice(extra);
    start(&args)
}

/// NET-17 (decision 0811): `serve` holds no slot, so eight players fit beside it. Ten minutes
/// of game time (36,000 ticks, played at 2 ms a tick) over UDP with 150 ms, 20 ms jitter, 5%
/// loss and 1% duplicates on every socket, the server's too. Six players start; two more join
/// by snapshot a third of the way in, filling all eight slots, and a ninth is told the session
/// is full; one player leaves with a goodbye and one vanishes half way. Every player streams
/// two hand poses and two grips that change on every tick (NET-18, decision 0812). Every
/// player still playing ends with the server's hash.
///
/// Ten processes at 2 ms a tick share the machine with whatever else runs, so a starved
/// process can fall behind real time or go quiet for seconds. The run allows 15 s of silence
/// instead of 5, and it checks the late joins by the ticks they started at, not by the clock.
#[test]
fn eight_players_beside_a_server_over_a_bad_network() {
    let ticks = 36_000u64;
    let tick_us = 2000u64;
    let dir = engine_host::temp_dir("serve-e2e-eight").unwrap();
    let addr = format!("127.0.0.1:{}", free_port());
    let config = write_config(
        dir.path(),
        json!({
            "scene": SCENE, "bind": addr, "players": 6, "max_ticks": ticks, "tick_us": tick_us,
            "status_every_s": 0, "timeout_s": 15.0,
            "simulate_link": {"latency_ms": 150, "jitter_ms": 20, "loss": 0.05, "duplicate": 0.01},
            // NET-18 (decision 0812): every player streams two hand poses and two grips.
            "streams": [
                {"name": "hand_l", "kind": "pose", "range_m": 2.0},
                {"name": "hand_r", "kind": "pose", "range_m": 2.0},
                {"name": "grip_l", "kind": "amount"},
                {"name": "grip_r", "kind": "amount"}
            ]
        }),
    );
    let server = start(&["serve", &config]);
    let half = (ticks / 2).to_string();
    let mut players: Vec<(String, Child)> = (0..4)
        .map(|i| {
            (
                format!("player {i}"),
                bad_client(&addr, ticks, tick_us, &["--streams", "--timeout-s", "15"]),
            )
        })
        .collect();
    let leaver = bad_client(&addr, ticks / 2, tick_us, &["--streams", "--timeout-s", "15"]);
    let vanisher = bad_client(
        &addr,
        ticks,
        tick_us,
        &["--streams", "--timeout-s", "15", "--vanish-at", &half],
    );
    // The server gathers six, then plays in real time; two more come a third of the way in.
    std::thread::sleep(Duration::from_micros(ticks * tick_us / 3));
    for i in 0..2 {
        players.push((
            format!("late player {i}"),
            bad_client(&addr, ticks, tick_us, &["--streams", "--timeout-s", "15"]),
        ));
    }
    // Time for both to be in on a busy machine, so the ninth finds every slot taken.
    std::thread::sleep(Duration::from_secs(10));
    let ninth = bad_client(&addr, ticks, tick_us, &["--streams", "--wait-s", "20"]);
    let (_, ninth) = finish(ninth, "ninth player", 120);
    eprintln!("ninth: {ninth}");
    assert_eq!(ninth["ok"], false, "{ninth}");
    assert!(ninth.to_string().contains("full"), "{ninth}");

    let secs = 2 * ticks * tick_us / 1_000_000 + 120;
    let reports: Vec<(String, Value)> = players
        .into_iter()
        .map(|(name, c)| {
            let (_, r) = finish(c, &name, secs);
            (name, r)
        })
        .collect();
    let (_, leaver) = finish(leaver, "leaver", secs);
    let (_, vanisher) = finish(vanisher, "vanisher", secs);
    let (_, s) = finish(server, "server", secs);
    eprintln!("server: {s}\nleaver: {leaver}\nvanisher: {vanisher}");
    for (name, r) in &reports {
        eprintln!("{name}: {r}");
    }
    assert_eq!(s["ok"], true, "{s}");
    assert_eq!(s["final_tick"], ticks, "{s}");
    assert_eq!(s["desyncs"], 0, "{s}");
    assert_eq!(s["players_joined"], 8, "{s}");
    assert_eq!(s["players_left_at_end"], 0, "{s}");
    let mut slots: Vec<u64> = reports.iter().map(|(_, r)| r["slot"].as_u64().unwrap()).collect();
    slots.extend([
        leaver["slot"].as_u64().unwrap(),
        vanisher["slot"].as_u64().unwrap(),
    ]);
    slots.sort_unstable();
    assert_eq!(
        slots,
        (0..8).collect::<Vec<u64>>(),
        "all eight slots are players'"
    );
    for (name, r) in &reports {
        assert_eq!(r["ok"], true, "{name}: {r}");
        assert_eq!(r["end"], "finished", "{name}: {r}");
        assert_eq!(r["final_hash"], s["final_hash"], "{name}: {r} vs {s}");
        assert!(
            r["traffic"]["lost_on_purpose"].as_u64().unwrap() > 0,
            "{name}: the bad network was on"
        );
    }
    for (_, r) in reports.iter().filter(|(n, _)| n.starts_with("late")) {
        assert!(
            r["joined_by_snapshot"] == true && r["start_tick"].as_u64().unwrap() > 0,
            "{r}"
        );
    }
    assert_eq!(leaver["final_tick"], ticks / 2, "{leaver}");
    assert_eq!(vanisher["end"], "vanished", "{vanisher}");
    // What each player sent and got, in kilobits a second of the run (2 ms ticks: about
    // eight times the traffic of 60 ticks a second).
    for (name, r) in &reports {
        let secs = r["seconds"].as_f64().unwrap_or(1.0).max(1e-3);
        let up = r["traffic"]["bytes_sent"].as_f64().unwrap() * 8.0 / secs / 1000.0;
        let down = r["traffic"]["bytes_received"].as_f64().unwrap() * 8.0 / secs / 1000.0;
        eprintln!("{name}: up {up:.0} kbit/s, down {down:.0} kbit/s");
    }
}
