//! NET-21 (decision 0817): [`Session`] over real sockets of this machine, three games in one
//! process: host, join, names, leave, rejoin, a host that leaves, a save loaded by the host.
#![cfg(feature = "join-code")]

use engine_core::Sim;
use engine_core::module::Module;
use engine_input::InputModule;
use engine_net::{
    HostAt, JoinAt, NetModule, Session, SessionNews, SessionOptions, SessionPhase, encode_snapshot,
    restore_snapshot,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Game {
    sim: Sim,
    session: Session,
    news: Vec<SessionNews>,
    /// State hashes by tick since the last look.
    hashes: BTreeMap<u64, String>,
}

impl Game {
    fn new() -> Self {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let text = std::fs::read_to_string(root.join("drift.scene.json")).unwrap();
        let modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
        Self {
            sim: Sim::with_modules(&text, Some("drift.scene.json"), 1, Arc::new(modules), root).unwrap(),
            session: Session::new(),
            news: Vec::new(),
            hashes: BTreeMap::new(),
        }
    }

    fn turn(&mut self, now: u64) {
        let ran = self.session.advance(&mut self.sim, now, &mut |_, _| {});
        if ran > 0 && self.session.phase() == SessionPhase::Playing {
            self.hashes.insert(self.sim.tick(), self.sim.state_hash());
        }
        while let Some(n) = self.session.news() {
            assert!(!matches!(n, SessionNews::OutOfStep { .. }), "{n:?}");
            self.news.push(n);
        }
    }

    fn jump(&mut self, v: f32) {
        let values = BTreeMap::from([("jump".to_string(), v)]);
        self.session.set_local(&self.sim, &values).unwrap();
    }

    fn sees(&self, action: &str) -> f32 {
        self.sim
            .world
            .get_resource::<engine_core::actions::ActionState>()
            .map_or(0.0, |a| a.value(action))
    }

    fn names(&self) -> Vec<(u8, String, bool)> {
        let p = self.session.players();
        p.into_iter().map(|p| (p.slot, p.name, p.here)).collect()
    }
}

fn options(name: &str) -> SessionOptions {
    SessionOptions {
        name: name.into(),
        actions: vec!["jump".into()],
        timeout_seconds: 20.0,
        ..SessionOptions::default()
    }
}

/// Runs the games in real time until `done`, at most ten seconds.
fn until(clock: Instant, games: &mut [Game], what: &str, mut done: impl FnMut(&[Game]) -> bool) {
    let start = Instant::now();
    while !done(games) {
        let waited = start.elapsed();
        assert!(
            waited < Duration::from_secs(10),
            "{what}: {:?}",
            games
                .iter()
                .map(|g| (&g.news, g.session.phase()))
                .collect::<Vec<_>>()
        );
        for g in games.iter_mut() {
            g.turn(clock.elapsed().as_micros() as u64);
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

fn playing(games: &[Game]) -> bool {
    games.iter().all(|g| g.session.phase() == SessionPhase::Playing)
}

/// At least `want` ticks that every pair of games ran have the same hash, and none another.
fn same_world(games: &mut [Game], want: usize) {
    let (first, rest) = games.split_first_mut().unwrap();
    for g in rest {
        let mut same = 0;
        for (tick, h) in &g.hashes {
            if let Some(theirs) = first.hashes.get(tick) {
                assert_eq!(h, theirs, "tick {tick}");
                same += 1;
            }
        }
        assert!(same >= want, "{same} ticks compared");
        g.hashes.clear();
    }
    first.hashes.clear();
}

fn run(clock: Instant, games: &mut [Game], ticks: u64) {
    let to = games[0].sim.tick() + ticks;
    until(clock, games, "ticks", |g| g.iter().all(|g| g.sim.tick() >= to));
}

#[test]
fn a_game_hosts_joins_leaves_comes_back_and_hosts_on() {
    let clock = Instant::now();
    let mut games = vec![Game::new(), Game::new(), Game::new()];
    // The host has played alone for a while, with its key down.
    games[0].sim.run(40);
    games[0]
        .session
        .host(HostAt::Address("127.0.0.1:0".into()), options("Ann\n "));
    until(clock, &mut games, "host", |g| g[0].session.hosts());
    assert_eq!(games[0].news, [SessionNews::Hosting]);
    let at = JoinAt::Address(games[0].session.address().unwrap().to_string());

    for (i, name) in [(1, "Bo"), (2, "Cy")] {
        games[i].session.join(at.clone(), options(name));
        until(clock, &mut games, "join", |g| playing(&g[..=i]));
        assert!(
            games[i]
                .news
                .contains(&SessionNews::Joined { slot: Some(i as u8) })
        );
    }
    run(clock, &mut games, 30);
    assert_eq!(
        games[1].names(),
        [
            (0, "Ann".into(), false),
            (1, "Bo".into(), true),
            (2, "Cy".into(), false)
        ]
    );
    assert_eq!(games[0].names()[2], (2, "Cy".into(), false));
    assert!(games[0].news.contains(&SessionNews::PlayerJoined { slot: 2 }));

    // A player's action reaches every world as its slot's, and no world as its own.
    games[1].jump(1.0);
    until(clock, &mut games, "jump", |g| {
        g.iter().all(|g| g.sees("p1.jump") == 1.0)
    });
    assert!(games.iter().all(|g| g.sees("jump") == 0.0));
    assert!(
        games[1]
            .session
            .actions(&games[1].sim.world)
            .unwrap()
            .pressed("jump")
    );
    run(clock, &mut games, 30);
    same_world(&mut games, 20);

    // Leaves, plays alone, and comes back into its slot.
    games[1].session.leave();
    until(clock, &mut games, "leave", |g| {
        g[0].news.contains(&SessionNews::PlayerLeft { slot: 1 }) && !g[1].session.leaving()
    });
    assert_eq!(games[1].session.phase(), SessionPhase::Off);
    let alone = games[1].sim.tick();
    until(clock, &mut games, "alone", |g| g[1].sim.tick() > alone + 5);
    assert!(games[1].sees("jump") == 1.0 && games[1].sees("p1.jump") == 0.0);
    assert!(games[1].session.rejoin());
    until(clock, &mut games, "rejoin", playing);
    assert_eq!(games[1].session.slot(), Some(1));
    // Its key is still down, and everybody hears of it again.
    until(clock, &mut games, "still down", |g| {
        g.iter().all(|g| g.sees("p1.jump") == 1.0)
    });
    games.iter_mut().for_each(|g| g.hashes.clear());
    run(clock, &mut games, 40);
    same_world(&mut games, 20);

    // The host goes back to an earlier world: the others follow.
    run(clock, &mut games, 10);
    let then = games[0].sim.tick();
    let save = encode_snapshot(&mut games[0].sim);
    run(clock, &mut games, 60);
    games.iter_mut().for_each(|g| g.hashes.clear());
    assert!(restore_snapshot(&mut games[0].sim, &save));
    until(clock, &mut games, "back", |g| {
        g.iter().all(|g| (then..then + 50).contains(&g.sim.tick()))
    });
    games.iter_mut().for_each(|g| g.hashes.clear());
    run(clock, &mut games, 40);
    same_world(&mut games, 20);
    assert!(games.iter().all(|g| g.sees("p1.jump") == 1.0), "held through it");

    // The host leaves: the lowest slot hosts on at once, and the host plays alone.
    let asked = clock.elapsed();
    games[0].session.leave();
    until(clock, &mut games, "migration", |g| {
        g[1].session.hosts() && g[2].news.contains(&SessionNews::HostChanged { slot: 1 })
    });
    assert!(
        clock.elapsed() - asked < Duration::from_secs(3),
        "not after the time-out"
    );
    let mut left = games.split_off(1);
    left.iter_mut().for_each(|g| g.hashes.clear());
    run(clock, &mut left, 60);
    same_world(&mut left, 30);
    assert_eq!(left[1].names(), [(1, "Bo".into(), false), (2, "Cy".into(), true)]);
    assert_eq!(games[0].session.phase(), SessionPhase::Off);
}

#[test]
fn a_join_that_cannot_work_says_why_and_the_game_goes_on() {
    let clock = Instant::now();
    let mut games = vec![Game::new()];
    games[0]
        .session
        .join(JoinAt::Address("nowhere".into()), options(""));
    let ended = |g: &[Game]| matches!(g[0].news.last(), Some(SessionNews::Ended { .. }));
    until(clock, &mut games, "refused", ended);
    games[0].news.clear();

    // Nobody there.
    let quick = SessionOptions {
        timeout_seconds: 1.0,
        ..options("")
    };
    games[0]
        .session
        .join(JoinAt::Address("127.0.0.1:9".into()), quick);
    until(clock, &mut games, "opening", |g| {
        g[0].session.phase() == SessionPhase::Joining
    });
    let tick = games[0].sim.tick();
    until(clock, &mut games, "nobody", ended);
    assert!(games[0].sim.tick() > tick + 20, "the game ran on meanwhile");
    assert_eq!(games[0].session.phase(), SessionPhase::Off);
}
