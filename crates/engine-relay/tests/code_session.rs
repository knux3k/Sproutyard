//! NET-22 (decision 0818) in one process and virtual time: a lockstep session whose host and
//! players meet by join code behind simulated home routers, and a relay that restarts.

use engine_core::Sim;
use engine_core::module::Module;
use engine_input::InputModule;
use engine_net::code_link::{CodeLink, KeySource, LinkState, Path};
use engine_net::meet::MAX_MEMBERS;
use engine_net::nat::{NatKind, NatNet, NatSocket, v4};
use engine_net::{
    Client, Datagram, Endpoint, Host, LockstepConfig, Micros, NetModule, PeerId, SessionEvent, Transport,
    apply_frame, encode_snapshot, restore_snapshot,
};
use engine_relay::{Relay, RelayConfig};
use std::collections::BTreeMap;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::Arc;

const TICK: Micros = 16_667;

type Link = CodeLink<NatSocket>;

struct World {
    net: NatNet,
    relay: Relay,
    socket: NatSocket,
    at: PeerId,
    now: Micros,
    restarts: u8,
}

impl World {
    fn new() -> Self {
        let net = NatNet::new();
        let at = v4(198, 51, 100, 7, 3478);
        let socket = net.public(at);
        Self {
            net,
            relay: Relay::new(RelayConfig::default(), [7; 32]),
            socket,
            at,
            now: 0,
            restarts: 0,
        }
    }

    fn socket(&self, n: u8, kind: NatKind) -> NatSocket {
        let r = self.net.router(Ipv4Addr::new(203, 0, 113, n), kind);
        self.net.behind(r, v4(192, 168, n, 20, 5000))
    }

    fn open(&mut self, n: u8, kind: NatKind) -> Link {
        let link = CodeLink::host(
            self.socket(n, kind),
            self.at,
            MAX_MEMBERS as u8,
            KeySource::new([n; 32]),
        );
        self.until_ready(link)
    }

    fn join(&mut self, n: u8, kind: NatKind, host: &mut Link) -> Link {
        let code = host.code().expect("the host's room is open");
        let link = CodeLink::join(self.socket(n, kind), self.at, code, KeySource::new([n; 32]));
        self.until_ready(link)
    }

    fn until_ready(&mut self, mut link: Link) -> Link {
        for _ in 0..50 {
            link.tick(self.now);
            self.step(TICK);
            if link.state() == LinkState::Ready {
                return link;
            }
        }
        panic!("no room: {:?}", link.state());
    }

    fn step(&mut self, by: Micros) {
        self.now += by;
        self.relay.poll(self.now, &mut self.socket, usize::MAX);
    }

    /// The relay program is stopped and started again: it knows nobody.
    fn restart_relay(&mut self) {
        self.restarts += 1;
        self.relay = Relay::new(RelayConfig::default(), [100 + self.restarts; 32]);
    }
}

fn make() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).unwrap();
    let modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    Sim::with_modules(&text, Some("drift.scene.json"), 1, Arc::new(modules), root).unwrap()
}

fn config() -> LockstepConfig {
    LockstepConfig {
        actions: vec!["jump".into(), "move_x".into(), "move_y".into()],
        hash_interval: 30,
        host_plays: false,
        late_join: true,
        timeout_us: 3_000_000,
        ..LockstepConfig::default()
    }
}

/// A server with no slot: session, sim and link.
struct Server {
    host: Host,
    sim: Sim,
    net: Endpoint<Link>,
}

impl Server {
    fn new(link: Link) -> Self {
        let net = Endpoint::new(link);
        Self {
            host: Host::new(config(), net.local(), 0, &[]),
            sim: make(),
            net,
        }
    }

    fn poll(&mut self, now: Micros) {
        self.host.poll(&mut self.net, now);
        while let Some(e) = self.host.event() {
            assert!(!matches!(e, SessionEvent::Desync { .. }), "{e:?}");
        }
    }

    fn tick(&mut self) {
        let f = self.host.next_frame();
        apply_frame(&mut self.sim, &config(), &f).unwrap();
        self.sim.step();
        if self.host.should_hash(self.sim.tick()) {
            let h = self.sim.state_hash();
            self.host.record_hash(self.sim.tick(), h.as_bytes());
        }
        if self.host.needs_snapshot() {
            let s = encode_snapshot(&mut self.sim);
            self.host.provide_snapshot(&s);
        }
        self.host.flush(&mut self.net);
    }
}

struct Player {
    client: Client,
    sim: Sim,
    net: Endpoint<Link>,
    n: u64,
    refused_hashes: u32,
}

impl Player {
    fn new(link: Link, n: u64) -> Self {
        Self {
            client: Client::new(config(), PeerId(1)),
            sim: make(),
            net: Endpoint::new(link),
            n,
            refused_hashes: 0,
        }
    }

    fn turn(&mut self, now: Micros) {
        self.client.poll(&mut self.net, now);
        while let Some(e) = self.client.event() {
            match e {
                SessionEvent::Welcomed {
                    snapshot: Some(s), ..
                } => assert!(restore_snapshot(&mut self.sim, &s)),
                SessionEvent::Desynced { .. } => self.refused_hashes += 1,
                SessionEvent::HostLost => panic!("player {} lost the host at {now}", self.n),
                _ => {}
            }
        }
        for _ in 0..self.client.frames_due() {
            // Every player moves in its own way, a change every few ticks.
            let t = self.sim.tick() / 7;
            let v = ((t * (self.n + 3) + self.n) % 3) as f32 - 1.0;
            let values = BTreeMap::from([("move_x".to_string(), v), ("move_y".to_string(), -v)]);
            self.client.set_local(&values);
            let Some(f) = self.client.next_frame() else { break };
            apply_frame(&mut self.sim, &config(), &f).unwrap();
            self.sim.step();
            if self.client.should_hash(self.sim.tick()) {
                let h = self.sim.state_hash();
                self.client.record_hash(self.sim.tick(), h.as_bytes());
            }
        }
        self.client.flush(&mut self.net);
    }

    fn path(&self) -> Option<Path> {
        self.net.socket().path(PeerId(1))
    }
}

/// Lets every player run the frames still on their way, then compares the states.
fn all_equal(w: &mut World, server: &mut Server, players: &mut [Player]) {
    for _ in 0..60 {
        w.step(TICK);
        server.poll(w.now);
        server.host.flush(&mut server.net);
        players.iter_mut().for_each(|p| p.turn(w.now));
    }
    let want = server.sim.state_hash();
    for p in players {
        assert_eq!(p.sim.tick(), server.sim.tick(), "player {}", p.n);
        assert_eq!(p.sim.state_hash(), want, "player {}", p.n);
        assert_eq!(p.refused_hashes, 0);
    }
}

/// Eight players behind routers of both kinds, 3,600 ticks. In the middle the relay restarts:
/// those with a direct path play on, those who needed the relay come back with the new code.
#[test]
fn eight_players_by_code_and_a_relay_restart_in_the_middle() {
    let mut w = World::new();
    let link = w.open(1, NatKind::Cone);
    let mut server = Server::new(link);
    let mut players = Vec::new();
    for n in 0..8u8 {
        // The server's cone router and a symmetric one cannot reach each other.
        let kind = if n % 4 == 3 {
            NatKind::Symmetric
        } else {
            NatKind::Cone
        };
        let link = {
            let code = server.net.socket().code().expect("a code");
            CodeLink::join(w.socket(10 + n, kind), w.at, code, KeySource::new([10 + n; 32]))
        };
        let link = w.until_ready(link);
        players.push(Player::new(link, u64::from(n)));
    }
    let play = |w: &mut World, server: &mut Server, players: &mut [Player], ticks: u64| {
        for _ in 0..ticks {
            w.step(TICK);
            server.poll(w.now);
            server.tick();
            players.iter_mut().for_each(|p| p.turn(w.now));
        }
    };
    play(&mut w, &mut server, &mut players, 1_800);
    assert_eq!(server.host.remote_players(), 8);
    let paths: Vec<Option<Path>> = players.iter().map(Player::path).collect();
    for (n, p) in paths.iter().enumerate() {
        let want = if n % 4 == 3 { Path::Relay } else { Path::Direct };
        assert_eq!(*p, Some(want), "player {n}");
    }
    all_equal(&mut w, &mut server, &mut players);

    let old = server.net.socket().code().unwrap();
    w.restart_relay();
    // Noticed by the next keep-alive (5 s); the two without a direct path are out by then.
    let mut direct: Vec<Player> = Vec::new();
    let mut relayed: Vec<Player> = Vec::new();
    for p in players {
        if p.path() == Some(Path::Direct) {
            direct.push(p);
        } else {
            relayed.push(p);
        }
    }
    play(&mut w, &mut server, &mut direct, 400);
    for p in &mut relayed {
        for _ in 0..3 {
            p.net.poll(w.now);
            w.step(TICK);
        }
        assert_eq!(p.net.socket().state(), LinkState::Failed("net.join.no_room"));
    }
    let new = server.net.socket().code().expect("a new room");
    assert_ne!(new, old);
    assert_eq!(server.host.remote_players(), 6, "the other two timed out");

    // The two come back from their own homes with the new code. Their member numbers in the
    // new room are those of two players of the old one who still play.
    for (i, p) in relayed.iter().enumerate() {
        let n = 30 + i as u8;
        let link = CodeLink::join(
            w.socket(n, NatKind::Symmetric),
            w.at,
            new,
            KeySource::new([n; 32]),
        );
        let link = w.until_ready(link);
        direct.push(Player::new(link, p.n));
    }
    play(&mut w, &mut server, &mut direct, 1_400);
    assert_eq!(server.host.remote_players(), 8);
    let mut ids = server.net.socket().peers();
    ids.sort();
    ids.dedup();
    assert_eq!(ids.len(), 8, "every player has an id of its own: {ids:?}");
    all_equal(&mut w, &mut server, &mut direct);
    assert_eq!(server.sim.tick(), 3_600);
}

/// An hour with nobody connected, then a relay restart, then a player.
#[test]
fn an_empty_server_keeps_its_room_for_an_hour_and_opens_another_after_a_restart() {
    let mut w = World::new();
    let mut host = w.open(1, NatKind::Cone);
    let code = host.code().unwrap();
    let idle = |w: &mut World, host: &mut Link, seconds: u64| {
        for _ in 0..seconds * 10 {
            w.step(100_000);
            host.tick(w.now);
        }
    };
    idle(&mut w, &mut host, 3_600);
    assert_eq!(host.code(), Some(code), "the same room all along");
    let guest = w.join(2, NatKind::Cone, &mut host);
    drop(guest);

    // The relay is down for a while: no answer, no new code, and no giving up.
    let old_relay = std::mem::replace(&mut w.relay, Relay::new(RelayConfig::default(), [99; 32]));
    drop(old_relay);
    let mut deaf = w.net.public(v4(198, 51, 100, 8, 3478));
    for _ in 0..600 {
        w.now += 100_000;
        host.tick(w.now);
        while w.socket.recv_from().is_some() {} // what reaches a dead program
        while deaf.recv_from().is_some() {}
    }
    assert_eq!(host.state(), LinkState::Ready);
    idle(&mut w, &mut host, 8);
    let new = host
        .code()
        .expect("a new room within one keep-alive and a resend");
    assert_ne!(new, code);
    assert_eq!(w.relay.stats().rooms, 1);

    let mut server = Server::new(host);
    let link = CodeLink::join(w.socket(3, NatKind::Cone), w.at, new, KeySource::new([3; 32]));
    let link = w.until_ready(link);
    let mut players = [Player::new(link, 1)];
    for _ in 0..300 {
        w.step(TICK);
        server.poll(w.now);
        server.tick();
        players[0].turn(w.now);
    }
    assert_eq!(server.host.remote_players(), 1);
    all_equal(&mut w, &mut server, &mut players);
}

/// A player whose direct path dies after the relay forgot the room is let go on both sides.
#[test]
fn a_direct_path_lost_without_a_room_ends_the_link() {
    let mut w = World::new();
    let mut host = w.open(1, NatKind::Cone);
    let mut guest = w.join(2, NatKind::Cone, &mut host);
    let run = |w: &mut World, host: &mut Link, guest: Option<&mut Link>, ticks: u32| {
        let mut guest = guest;
        for _ in 0..ticks {
            w.step(20_000);
            host.tick(w.now);
            if let Some(g) = guest.as_mut() {
                g.tick(w.now);
            }
        }
    };
    run(&mut w, &mut host, Some(&mut guest), 200);
    assert_eq!(guest.path(PeerId(1)), Some(Path::Direct));
    w.restart_relay();
    run(&mut w, &mut host, Some(&mut guest), 1_000);
    assert_eq!(guest.state(), LinkState::Ready);
    assert_eq!(guest.path(PeerId(1)), Some(Path::Direct));
    // The guest's machine goes silent: the host forgets it in time, the guest finds no way.
    run(&mut w, &mut host, None, 2_000);
    assert!(host.peers().is_empty());
    for _ in 0..2_000 {
        w.step(20_000);
        guest.tick(w.now);
    }
    assert_eq!(guest.state(), LinkState::Failed("net.join.no_room"));
}

/// The host of a room sends to everyone, so its allowance at the relay grows with the room.
#[test]
fn a_hosts_allowance_counts_for_each_player() {
    let mut w = World::new();
    w.relay = Relay::new(
        RelayConfig {
            bytes_per_s: 10_000,
            burst_bytes: 10_000,
            ..RelayConfig::default()
        },
        [7; 32],
    );
    let mut host = w.open(1, NatKind::Symmetric).relay_only();
    let mut guests: Vec<Link> = (2..6)
        .map(|n| {
            let g = w.join(n, NatKind::Symmetric, &mut host).relay_only();
            host.tick(w.now);
            g
        })
        .collect();
    let mut got = [0usize; 4];
    for _ in 0..500 {
        w.step(20_000);
        host.tick(w.now);
        for (g, n) in guests.iter_mut().zip(&mut got) {
            g.tick(w.now);
            while let Some((_, b)) = g.recv_from() {
                *n += b.len();
            }
        }
        for id in host.peers() {
            host.send_to(id, &[1; 120]).unwrap(); // about 8,000 bytes a second to each
        }
    }
    for n in got {
        assert!(n > 50_000, "ten seconds at 6,000 bytes a second: {got:?}");
    }
    assert_eq!(w.relay.stats().rate_dropped, 0);
}
