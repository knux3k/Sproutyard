//! NET-22 (decision 0818): `sproutyard serve` with a relay, as a process, and eight
//! `netplay join --code` processes over real UDP sockets on 127.0.0.1. The relay runs inside
//! the test (its program is this same loop and has its own test), so it can be restarted.

use engine_net::UdpDatagram;
use engine_relay::{Relay, RelayConfig};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::time::{Duration, Instant};

const SCENE: &str = "examples/coop.scene.json";

fn start(args: &[&str]) -> Child {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_sproutyard"));
    cmd.arg("--project")
        .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .arg("--json")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    engine_host::spawn(cmd).unwrap_or_else(|e| panic!("start {args:?}: {e}"))
}

/// The relay on a thread; each rise of `restarts` replaces it with one that knows nobody.
struct RelayThread {
    addr: String,
    stop: Arc<AtomicBool>,
    restarts: Arc<AtomicU8>,
    thread: Option<std::thread::JoinHandle<u64>>,
}

impl RelayThread {
    fn start() -> Self {
        let mut socket = UdpDatagram::bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let addr = socket.local_addr().unwrap().to_string();
        let (stop, restarts) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicU8::new(0)));
        let (s, r) = (Arc::clone(&stop), Arc::clone(&restarts));
        let thread = std::thread::spawn(move || {
            let clock = Instant::now();
            let mut life = 0;
            let mut relay = Relay::new(RelayConfig::default(), [1; 32]);
            let mut forwarded = 0;
            while !s.load(Ordering::Relaxed) {
                let now = r.load(Ordering::Relaxed);
                if now != life {
                    life = now;
                    forwarded += relay.stats().forwarded;
                    relay = Relay::new(RelayConfig::default(), [1 + life; 32]);
                }
                if relay.poll(clock.elapsed().as_micros() as u64, &mut socket, 256) == 0 {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            forwarded + relay.stats().forwarded
        });
        Self {
            addr,
            stop,
            restarts,
            thread: Some(thread),
        }
    }

    fn stop(mut self) -> u64 {
        self.stop.store(true, Ordering::Relaxed);
        self.thread.take().unwrap().join().unwrap()
    }
}

fn report(mut child: Child, name: &str, secs: u64) -> Value {
    let deadline = Instant::now() + Duration::from_secs(secs);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            panic!("{name} did not finish in time");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let (mut out, mut err) = (String::new(), String::new());
    child.stdout.take().unwrap().read_to_string(&mut out).unwrap();
    child.stderr.take().unwrap().read_to_string(&mut err).unwrap();
    serde_json::from_str(out.trim()).unwrap_or_else(|e| panic!("{name}: {e}\n{out}\n{err}"))
}

/// The next line of the server that says `status: room`.
fn next_code(lines: &std::sync::mpsc::Receiver<Value>) -> String {
    loop {
        let v = lines.recv_timeout(Duration::from_secs(60)).expect("a join code");
        if v["status"] == "room" {
            return v["code"].as_str().unwrap().to_string();
        }
    }
}

#[test]
fn eight_players_join_a_server_by_code_and_one_more_after_a_relay_restart() {
    let relay = RelayThread::start();
    let dir = engine_host::temp_dir("serve-by-code").unwrap();
    let config = dir.path().join("server.json");
    let body = json!({
        "scene": SCENE, "relay": relay.addr, "players": 8, "max_ticks": 14_000, "tick_us": 2000,
        "bind": "0.0.0.0:0", "timeout_s": 10.0, "status_every_s": 1,
    });
    std::fs::write(&config, body.to_string()).unwrap();
    let mut server = start(&["serve", config.to_str().unwrap()]);
    let out = BufReader::new(server.stdout.take().unwrap());
    let (tx, lines) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        for l in out.lines().map_while(Result::ok) {
            let v: Value = serde_json::from_str(&l).unwrap_or_else(|e| panic!("{e}: {l}"));
            if tx.send(v).is_err() {
                break;
            }
        }
    });
    let code = next_code(&lines);
    let join = |code: &str, ticks: &str, extra: &[&str]| {
        let mut args = vec![
            "netplay",
            "join",
            SCENE,
            "--relay",
            &relay.addr,
            "--code",
            code,
            "--ticks",
            ticks,
            "--tick-us",
            "2000",
            "--timeout-s",
            "10",
            "--latency-ms",
            "40",
            "--loss",
            "0.02",
        ];
        args.extend_from_slice(extra);
        start(&args)
    };
    let lower = code.to_lowercase(); // as a person types it
    let players: Vec<Child> = (0..8)
        .map(|i| {
            if i == 7 {
                join(&code, "3600", &["--relay-only"])
            } else {
                join(&lower, "3600", &[])
            }
        })
        .collect();
    let reports: Vec<Value> = players
        .into_iter()
        .enumerate()
        .map(|(i, c)| report(c, &format!("player {i}"), 120))
        .collect();
    for (i, r) in reports.iter().enumerate() {
        eprintln!("player {i}: {r}");
        assert_eq!(r["ok"], true, "player {i}: {r}");
        assert_eq!(r["final_tick"], 3_600, "player {i}: {r}");
        assert_eq!(r["final_hash"], reports[0]["final_hash"], "player {i}: {r}");
        // Members of a room also find each other, so a path count says more than the server.
        let sent = |by: &str| r["room"][by].as_u64().unwrap();
        if i == 7 {
            assert_eq!(sent("direct"), 0, "player {i}: {r}");
            assert!(sent("sent_through_relay") > 100, "player {i}: {r}");
        } else {
            assert!(sent("sent_direct") > 100, "player {i}: {r}");
        }
    }

    // A wrong code is an answer, not a wait.
    let wrong = report(join("7KQ2M-X9TPA-4HDNR-B0WEZ", "60", &[]), "wrong code", 60);
    assert_eq!(wrong["ok"], false);
    assert!(wrong.to_string().contains("net.join.no_room"), "{wrong}");

    relay.restarts.fetch_add(1, Ordering::Relaxed);
    let new = next_code(&lines);
    assert_ne!(new, code);
    let late = report(join(&new, "14000", &[]), "late player", 120);
    assert_eq!(late["ok"], true, "{late}");
    assert_eq!(late["joined_by_snapshot"], true, "{late}");

    let deadline = Instant::now() + Duration::from_secs(120);
    while server.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "the server did not finish in time");
        std::thread::sleep(Duration::from_millis(20));
    }
    reader.join().unwrap();
    let last = lines.try_iter().last().expect("the server's report");
    eprintln!("server: {last}\nlate: {late}");
    assert_eq!(last["ok"], true, "{last}");
    assert_eq!(last["players_joined"], 9, "{last}");
    assert_eq!(last["rooms_opened"], 2, "{last}");
    assert_eq!(last["desyncs"], 0, "{last}");
    assert_eq!(late["final_hash"], last["final_hash"], "{late} vs {last}");
    let forwarded = relay.stop();
    assert!(forwarded > 500, "the eighth player's frames: {forwarded}");
}

/// `netplay host --relay` for players without a server: the code goes to a file (and stderr).
#[test]
fn a_player_hosts_by_code() {
    let relay = RelayThread::start();
    let dir = engine_host::temp_dir("host-by-code").unwrap();
    let file = dir.path().join("code");
    let file = file.to_str().unwrap();
    let common = ["--relay", &relay.addr, "--ticks", "300", "--tick-us", "2000"];
    let mut args = vec!["netplay", "host", SCENE, "--wait-for", "1", "--code-file", file];
    args.extend_from_slice(&common);
    let host = start(&args);
    let begun = Instant::now();
    let code = loop {
        if let Ok(c) = std::fs::read_to_string(file) {
            break c;
        }
        assert!(begun.elapsed().as_secs() < 60, "no code");
        std::thread::sleep(Duration::from_millis(20));
    };
    let mut args = vec!["netplay", "join", SCENE, "--code", &code];
    args.extend_from_slice(&common);
    let guest = report(start(&args), "guest", 60);
    let host = report(host, "host", 60);
    assert_eq!(
        (&guest["ok"], &host["ok"]),
        (&json!(true), &json!(true)),
        "{guest}\n{host}"
    );
    assert_eq!(guest["final_hash"], host["final_hash"], "{guest} vs {host}");
    relay.stop();
}
