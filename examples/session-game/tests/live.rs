//! The example game in a headset and in a window, in a session with a game without a screen
//! (NET-21, decision 0817). Needs a display and an OpenXR runtime: CI runs it beside Monado's
//! simulated headset, with `SPROUTYARD_XR_RUNTIME=1`.

mod common;

use engine_sdk::{HostAt, Session, SessionNews, SessionOptions, SessionPhase};
use serde_json::{Value, json};
use sproutyard_example_session_game::engine;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// The run on the screen ends at this tick of the world it shows.
const TICKS: u64 = 300;

#[test]
fn a_headset_and_a_window_run_only_the_sessions_ticks() {
    if std::env::var("SPROUTYARD_XR_RUNTIME").as_deref() != Ok("1") {
        eprintln!("skipped: set SPROUTYARD_XR_RUNTIME=1 with a display and an OpenXR runtime");
        return;
    }
    let (addr, _stop) = common::relay();
    for command in ["xr", "run"] {
        plays(command, &addr);
    }
}

fn plays(command: &str, relay: &str) {
    let scene = Path::new(env!("CARGO_MANIFEST_DIR")).join("session.scene.json");
    let mut sim = engine()
        .unwrap()
        .load_file(&scene, "session.scene.json", 1)
        .unwrap();
    let (mut session, clock) = (Session::new(), Instant::now());
    let options = SessionOptions {
        actions: vec!["walk".into()],
        timeout_seconds: 30.0, // a busy machine starts a headset slowly
        ..SessionOptions::default()
    };
    session.host(HostAt::Relay(relay.into()), options);
    let dir = engine_host::temp_dir("session-live").unwrap();
    let mut screen: Option<Child> = None;
    let (mut joined_at, mut next) = (None, 0);
    loop {
        let now = clock.elapsed().as_micros() as u64;
        // One tick in 200 ms until the other game is up, which takes it a while.
        if session.run_tick(&mut sim, now >= next, now) {
            sim.step();
            session.ticked(&mut sim, now);
            next = now.max(next) + if joined_at.is_some() { 16_667 } else { 200_000 };
        }
        session.frame(&mut sim, now);
        while let Some(news) = session.news() {
            match news {
                SessionNews::PlayerJoined { slot: 1 } => joined_at = Some(sim.tick()),
                SessionNews::OutOfStep { .. } => panic!("{command}: {news:?}"),
                _ => {}
            }
        }
        if screen.is_none()
            && let Some(code) = session.code()
        {
            screen = Some(start(command, dir.path(), &scene, relay, code));
        }
        if let Some(c) = screen.as_mut()
            && c.try_wait().unwrap().is_some()
        {
            break;
        }
        assert!(
            clock.elapsed() < Duration::from_secs(150),
            "{command}: {:?}",
            session.players()
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(session.phase(), SessionPhase::Playing);
    let out = screen.unwrap().wait_with_output().unwrap();
    let (text, errors) = (
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr),
    );
    assert!(out.status.success(), "{command}: {text}\n{errors}");
    let v: Value = serde_json::from_str(text.trim()).unwrap_or_else(|e| panic!("{command}: {e}: {text}"));
    let (seat, (compared, differed)) = (&v["session"], session.compared());
    eprintln!("{command}: {seat}, {compared} hashes compared");
    assert_eq!(
        (&seat["slot"], &seat["problem"]),
        (&json!(1), &Value::Null),
        "{v}"
    );
    // Every tick since it came in, and none more.
    let shared = seat["shared_ticks"].as_u64().unwrap();
    let most = TICKS + 1 - joined_at.unwrap();
    assert!(
        shared > 60 && shared <= most,
        "{command}: {shared} of at most {most}"
    );
    assert!(
        compared > 0 && differed == 0,
        "{command}: {differed} of {compared}"
    );
    // Its stick was held from before it came in: it walked its marker in the host's world.
    let mut q = sim
        .world
        .query::<(&sproutyard_example_session_game::Walker, &engine_sdk::Transform)>();
    let at = q.iter(&sim.world).find(|(w, _)| w.slot == 1).unwrap().1;
    assert!(at.translation.x > -2.0, "{:?}", at.translation);
}

/// The game's own program, on its scene with the code typed in, and its keys: `walk` and then
/// `join`.
fn start(command: &str, dir: &Path, scene: &Path, relay: &str, code: &str) -> Child {
    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(scene).unwrap()).unwrap();
    for e in v["entities"].as_array_mut().unwrap() {
        if e["name"] == "lobby" {
            e["components"]["Lobby"] = json!({ "relay": relay, "code": code, "name": "Screen" });
        }
    }
    std::fs::write(dir.join("session.scene.json"), v.to_string()).unwrap();
    std::fs::copy(
        scene.with_file_name("session.actions.json"),
        dir.join("session.actions.json"),
    )
    .unwrap();
    let keys = json!({ "format": "marionette.input-events", "version": 1, "events": [
        { "tick": 2, "input": "key:KeyD", "value": 1.0 },
        { "tick": 4, "input": "key:KeyJ", "value": 1.0 },
        { "tick": 5, "input": "key:KeyJ", "value": 0.0 },
    ]});
    std::fs::write(dir.join("keys.json"), keys.to_string()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_session-game"));
    cmd.current_dir(dir)
        .args(["--json", command, "session.scene.json", "--mute"])
        .args(["--ticks", &TICKS.to_string(), "--input", "keys.json"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if command == "xr" {
        cmd.args(["--scale", "0.25", "--msaa", "1"]);
    } else {
        cmd.args(["--size", "320x180"]);
    }
    engine_host::spawn(cmd).unwrap()
}
