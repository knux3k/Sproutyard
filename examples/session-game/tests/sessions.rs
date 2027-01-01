//! Three processes of the example game play together by its own menu and code alone (NET-21,
//! decision 0817): host, join by code through a relay, roster, leave, come back, and the host
//! leaving. Headless: each process calls `Session::advance` with the time.

use engine_input::InputEvent;
use engine_sdk::{Session, SessionPhase, Sim, Transform};
use serde_json::{Value, json};
use sproutyard_example_session_game::{Lobby, Walker, engine, menu};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

mod common;
use common::relay;

/// Set for the processes this test starts.
const PLAYER: &str = "SPROUTYARD_TEST_SESSION_PLAYER";

/// Not a test of its own: one player's process. It presses what each line of its input says
/// (`join`, `walk 1`, `code <text>`) and prints what it sees.
#[test]
fn the_player() {
    let Ok(start) = std::env::var(PLAYER) else {
        return;
    };
    let (name, relay) = start.split_once(' ').expect("name and relay");
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("session.scene.json");
    let mut sim = engine()
        .expect("engine")
        .load_file(&path, "session.scene.json", 1)
        .expect("scene");
    with_lobby(&mut sim, |l| {
        l.relay = relay.into();
        l.name = name.into();
    });
    let (mut session, mut game, clock) = (Session::new(), menu(), Instant::now());
    let (send, lines) = channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    let mut release: Option<String> = None;
    let mut told = Instant::now();
    loop {
        // A press is down for one tick at least, then up.
        if let Some(action) = release.take() {
            press(&mut session, &mut sim, &action, 0.0);
        }
        match lines.try_recv() {
            Ok(line) => match line.split_once(' ') {
                Some(("code", code)) => with_lobby(&mut sim, |l| l.code = code.into()),
                Some((action, value)) => {
                    press(&mut session, &mut sim, action, value.parse().expect("a number"));
                }
                None => {
                    press(&mut session, &mut sim, &line, 1.0);
                    release = Some(line);
                }
            },
            Err(TryRecvError::Empty) => {}
            Err(TryRecvError::Disconnected) => break,
        }
        let mut now = clock.elapsed().as_micros() as u64;
        while session.advance(&mut sim, now, &mut game) == 0 && told.elapsed() < Duration::from_millis(40) {
            std::thread::sleep(Duration::from_millis(1));
            now = clock.elapsed().as_micros() as u64;
        }
        if told.elapsed() > Duration::from_millis(20) {
            told = Instant::now();
            println!("\n{}", sees(&mut sim, &session));
        }
    }
    while session.quit(clock.elapsed().as_micros() as u64) {
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn with_lobby(sim: &mut Sim, change: impl Fn(&mut Lobby)) {
    let mut q = sim.world.query::<&mut Lobby>();
    q.iter_mut(&mut sim.world).for_each(|mut l| change(&mut l));
}

fn press(session: &mut Session, sim: &mut Sim, action: &str, value: f32) {
    let event = InputEvent {
        tick: sim.tick(),
        action: Some(action.into()),
        value,
        ..InputEvent::default()
    };
    if !session.feed(sim, std::slice::from_ref(&event)).expect("fed") {
        engine_input::feed(&mut sim.world, &[event]).expect("fed");
    }
}

fn sees(sim: &mut Sim, session: &Session) -> Value {
    let mut q = sim.world.query::<(&Walker, &Transform)>();
    let mut at: Vec<(u32, f32)> = q
        .iter(&sim.world)
        .map(|(w, t)| (w.slot, t.translation.x))
        .collect();
    at.sort_by_key(|w| w.0);
    let (compared, differed) = session.compared();
    json!({
        "tick": sim.tick(),
        "playing": session.phase() == SessionPhase::Playing,
        "hosts": session.hosts(),
        "slot": session.slot(),
        "code": session.code(),
        "players": session.players().iter().map(|p| format!("{}{}", p.slot, p.name)).collect::<Vec<_>>(),
        "x": at.iter().map(|w| w.1).collect::<Vec<_>>(),
        "compared": compared,
        "differed": differed,
        "problem": session.problem(),
    })
}

/// A player's process, its keyboard, and what it said last.
struct Player {
    child: Child,
    keys: Option<ChildStdin>,
    lines: Receiver<Value>,
    last: Value,
}

impl Player {
    fn start(name: &str, relay: &str) -> Self {
        let mut cmd = Command::new(std::env::current_exe().unwrap());
        cmd.args(["--exact", "the_player", "--nocapture"])
            .env(PLAYER, format!("{name} {relay}"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        let mut child = engine_host::spawn(cmd).unwrap();
        let (send, lines) = channel();
        let out = BufReader::new(child.stdout.take().unwrap());
        std::thread::spawn(move || {
            for v in out
                .lines()
                .map_while(Result::ok)
                .filter_map(|l| serde_json::from_str(&l).ok())
            {
                if send.send(v).is_err() {
                    break;
                }
            }
        });
        let keys = child.stdin.take();
        Self {
            child,
            keys,
            lines,
            last: Value::Null,
        }
    }

    fn press(&mut self, line: &str) {
        writeln!(self.keys.as_mut().unwrap(), "{line}").unwrap();
    }

    fn until(&mut self, what: &str, done: impl Fn(&Value) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(30);
        while !done(&self.last) {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(v) => self.last = v,
                Err(e) => panic!("{what}: {e}: {}", self.last),
            }
        }
    }

    fn players(&mut self, want: &[&str]) {
        self.until(&format!("players {want:?}"), |v| v["players"] == json!(want));
    }

    /// Goes on for `more` hash checks from now; none may differ.
    fn checks(&mut self, more: u64) {
        while let Ok(v) = self.lines.try_recv() {
            self.last = v;
        }
        let to = self.last["compared"].as_u64().unwrap() + more;
        self.until("hash checks", |v| v["compared"].as_u64() >= Some(to));
        assert_eq!(self.last["differed"], 0, "{}", self.last);
    }

    fn close(mut self) {
        self.keys = None;
        assert!(self.child.wait().unwrap().success());
    }
}

#[test]
fn a_game_hosts_joins_leaves_comes_back_and_hosts_on_from_its_own_menu() {
    let (addr, _stop) = relay();
    let mut ann = Player::start("Ann", &addr);
    let mut bo = Player::start("Bo", &addr);
    let mut cy = Player::start("Cy", &addr);

    ann.press("host");
    ann.until("a code", |v| v["hosts"] == true && v["code"].is_string());
    let code = ann.last["code"].as_str().unwrap().to_string();
    for p in [&mut bo, &mut cy] {
        p.press(&format!("code {code}"));
        p.press("join");
        p.until("in", |v| v["playing"] == true);
    }
    let all = ["0Ann", "1Bo", "2Cy"];
    for p in [&mut ann, &mut bo, &mut cy] {
        p.players(&all);
    }
    assert_eq!(bo.last["slot"], 1);

    // Bo's stick walks Bo's marker in everybody's world.
    bo.press("walk 1");
    for p in [&mut ann, &mut bo, &mut cy] {
        p.until("Bo walks", |v| v["x"][1].as_f64() > Some(-2.0));
        assert_eq!(p.last["x"][0], -3.5, "{}", p.last);
    }
    bo.press("walk 0");
    ann.checks(4);

    // Leaves, plays alone in the world it has, and is back in its slot.
    bo.press("leave");
    bo.until("alone", |v| v["playing"] == false);
    ann.players(&["0Ann", "2Cy"]);
    bo.press("rejoin");
    bo.players(&all);
    assert_eq!(bo.last["slot"], 1);
    ann.checks(4);

    // The host leaves: Bo hosts on, and nobody's world is another.
    ann.press("leave");
    bo.until("hosts on", |v| v["hosts"] == true);
    for p in [&mut bo, &mut cy] {
        p.players(&["1Bo", "2Cy"]);
    }
    cy.press("walk -1");
    bo.until("Cy walks", |v| v["x"][2].as_f64() < Some(-1.8));
    bo.checks(4);
    ann.until("alone", |v| v["playing"] == false);
    for p in [ann, bo, cy] {
        p.close();
    }
}
