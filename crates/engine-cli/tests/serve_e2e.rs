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

/// A config with a relay or a typo is refused with a sentence, never a half start.
#[test]
fn bad_config_is_refused() {
    let dir = engine_host::temp_dir("serve-e2e-bad").unwrap();
    for (config, word) in [
        (json!({"scene": SCENE, "relay": "relay.example:1"}), "relay"),
        (json!({"scene": SCENE, "prot": 1}), "unknown field"),
        (json!({"scene": SCENE, "players": 8}), "players"),
        (json!({"scene": "no/such.scene.json"}), "no/such"),
    ] {
        let path = write_config(dir.path(), config);
        let (_, r) = finish(start(&["serve", &path]), "refused", 30);
        assert_eq!(r["ok"], false, "{r}");
        assert!(r.to_string().contains(word), "{word}: {r}");
    }
}
