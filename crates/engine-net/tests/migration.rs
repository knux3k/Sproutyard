//! Host migration and rejoining at the protocol level (decisions 0576 and 0577): no sims,
//! each peer's "state" is the list of frames it ran, and a snapshot copies the host's list.
//! These cases need a peer to miss frames on purpose, which `simulate` does not script.

use engine_net::{
    Client, Delivery, Endpoint, Frame, Host, LinkConditions, LockstepConfig, LoopbackNet, LoopbackSocket,
    PeerId, RosterEvent, SessionEvent, Transport,
};
use std::collections::BTreeMap;

const STEP: u64 = 16_667;

enum Role {
    Host(Box<Host>),
    Client(Box<Client>),
}

struct Peer {
    t: Endpoint<LoopbackSocket>,
    role: Role,
    /// Frames run, by tick: the stand-in for the sim's state.
    log: BTreeMap<u64, Frame>,
    gone: bool,
    resynced: bool,
}

fn cfg() -> LockstepConfig {
    LockstepConfig {
        actions: vec!["fire".into(), "move".into()],
        timeout_us: 1_000_000,
        host_migration: true,
        ..LockstepConfig::default()
    }
}

fn values(tick: u64, who: u64) -> BTreeMap<String, f32> {
    BTreeMap::from([
        ("fire".to_string(), ((tick / 7 + who) % 2) as f32),
        ("move".to_string(), ((tick / 11 + who) % 3) as f32 - 1.0),
    ])
}

struct Session {
    net: LoopbackNet,
    peers: Vec<Peer>,
}

impl Session {
    /// A host and `clients` clients over a perfect link.
    fn new(clients: usize) -> Self {
        let net = LoopbackNet::new(1, LinkConditions::default());
        let ht = Endpoint::new(net.endpoint());
        let cts: Vec<_> = (0..clients).map(|_| Endpoint::new(net.endpoint())).collect();
        let ids: Vec<PeerId> = cts.iter().map(|t| t.local()).collect();
        let host = Host::new(cfg(), ht.local(), 0, &ids);
        let mut peers = vec![Peer {
            t: ht,
            role: Role::Host(Box::new(host)),
            log: BTreeMap::new(),
            gone: false,
            resynced: false,
        }];
        for t in cts {
            let c = Client::new(cfg(), peers[0].t.local());
            peers.push(Peer {
                t,
                role: Role::Client(Box::new(c)),
                log: BTreeMap::new(),
                gone: false,
                resynced: false,
            });
        }
        Self { net, peers }
    }

    fn id(&self, i: usize) -> PeerId {
        self.peers[i].t.local()
    }

    fn host_index(&self) -> Option<usize> {
        self.peers
            .iter()
            .position(|p| !p.gone && matches!(p.role, Role::Host(_)))
    }

    /// One fixed step; the host makes frames until `end`.
    fn step(&mut self, end: u64) {
        self.net.advance(STEP);
        let now = self.net.now();
        let host_log = self.host_index().map(|h| self.peers[h].log.clone());
        let mut promote = None;
        for (i, p) in self.peers.iter_mut().enumerate().filter(|(_, p)| !p.gone) {
            match &mut p.role {
                Role::Host(h) => {
                    h.poll(&mut p.t, now);
                    if h.next_tick() < end {
                        h.set_local(&values(h.next_tick(), i as u64));
                        let f = h.next_frame();
                        p.log.insert(f.tick, f);
                        if h.needs_snapshot() {
                            h.provide_snapshot(b"snapshot");
                        }
                    }
                    h.flush(&mut p.t);
                    while h.event().is_some() {}
                }
                Role::Client(c) => {
                    c.poll(&mut p.t, now);
                    while let Some(e) = c.event() {
                        match e {
                            SessionEvent::Welcomed {
                                start_tick,
                                snapshot: Some(_),
                                ..
                            } => {
                                // A snapshot is the host's state at `start_tick`.
                                let log = host_log.as_ref().expect("a host sent it");
                                p.log = log.range(..start_tick).map(|(k, f)| (*k, f.clone())).collect();
                                p.resynced = true;
                            }
                            SessionEvent::Promoted { .. } => promote = Some(i),
                            SessionEvent::HostLost => panic!("peer {i} lost the session"),
                            _ => {}
                        }
                    }
                    c.set_local(&values(c.next_tick(), i as u64));
                    while let Some(f) = c.next_frame() {
                        p.log.insert(f.tick, f);
                    }
                    c.flush(&mut p.t);
                }
            }
        }
        if let Some(i) = promote {
            let p = &mut self.peers[i];
            let Role::Client(c) =
                std::mem::replace(&mut p.role, Role::Client(Box::new(Client::new(cfg(), PeerId(0)))))
            else {
                unreachable!()
            };
            p.role = Role::Host(Box::new(c.into_host(now).expect("a player can take over")));
        }
    }

    fn down(&mut self, i: usize, down: bool) {
        self.net.set_down(self.id(i), down);
    }

    fn kill(&mut self, i: usize) {
        self.down(i, true);
        self.peers[i].gone = true;
    }

    fn tick_of(&self, i: usize) -> u64 {
        match &self.peers[i].role {
            Role::Host(h) => h.next_tick(),
            Role::Client(c) => c.next_tick(),
        }
    }

    /// Steps until the host has made `end` frames and every peer left has run them.
    fn finish(&mut self, end: u64) {
        for _ in 0..2000 {
            self.step(end);
            if (0..self.peers.len()).all(|i| self.peers[i].gone || self.tick_of(i) == end) {
                return;
            }
        }
        panic!("the session did not finish");
    }

    /// Every peer left ran the same frames as the host, from `from` on.
    fn assert_same(&self, from: u64, end: u64) {
        let h = self.host_index().expect("a host");
        let want: Vec<&Frame> = self.peers[h].log.range(from..end).map(|(_, f)| f).collect();
        assert_eq!(want.len() as u64, end - from);
        for p in self.peers.iter().filter(|p| !p.gone) {
            let got: Vec<&Frame> = p.log.range(from..end).map(|(_, f)| f).collect();
            assert_eq!(got, want);
        }
    }
}

fn run_to(s: &mut Session, tick: u64, end: u64) {
    let h = s.host_index().expect("a host");
    while s.tick_of(h) < tick {
        s.step(end);
    }
}

#[test]
fn a_player_ahead_of_the_new_host_is_resynced() {
    let mut s = Session::new(2);
    // Slot 1 hears nothing from tick 50; slot 2 gets frames up to 60; then the host dies.
    run_to(&mut s, 50, 300);
    s.down(1, true);
    run_to(&mut s, 60, 300);
    s.kill(0);
    s.step(300); // the old host's last packets land while slot 1 still hears nothing
    s.down(1, false);
    s.finish(300);
    let new_host = s.host_index().expect("a new host");
    assert_eq!(new_host, 1, "the lowest slot left");
    assert!(s.peers[2].resynced, "slot 2 was ahead and got a snapshot");
    s.assert_same(0, 300);
    // The new host's first own frame lets the old host go.
    let leave = s.peers[1]
        .log
        .values()
        .find(|f| f.roster.contains(&RosterEvent::Leave { slot: 0 }));
    assert!(leave.is_some_and(|f| f.tick >= 45 && f.tick < 60), "{leave:?}");
}

#[test]
fn a_player_behind_the_new_host_gets_the_frames_it_lacks() {
    let mut s = Session::new(2);
    run_to(&mut s, 40, 300);
    s.down(2, true);
    run_to(&mut s, 60, 300);
    s.kill(0);
    s.step(300);
    s.down(2, false);
    s.finish(300);
    assert_eq!(s.host_index(), Some(1));
    assert!(!s.peers[2].resynced, "frames, not a snapshot");
    // Ticks 40 to 59 came from the old host through the new one, unchanged.
    s.assert_same(0, 300);
}

#[test]
fn held_actions_survive_a_migration() {
    // The new host and the survivor send every action again after the switch, so the
    // frames after it set every action of every player left.
    let mut s = Session::new(2);
    run_to(&mut s, 100, 400);
    s.kill(0);
    s.finish(400);
    let h = s.host_index().expect("a new host");
    let after: Vec<&Frame> = s.peers[h].log.range(100..).map(|(_, f)| f).collect();
    for slot in [1u8, 2] {
        for action in [0u16, 1] {
            assert!(
                after
                    .iter()
                    .any(|f| f.inputs.iter().any(|&(s, a, _)| s == slot && a == action)),
                "slot {slot} action {action} sent again"
            );
        }
    }
}

#[test]
fn hostile_bytes_never_panic() {
    // Random messages on both channels, both ways, from a stranger and from a player.
    let mut s = Session::new(1);
    let mut stranger = Endpoint::new(s.net.endpoint());
    let host = s.id(0);
    let client = s.id(1);
    let mut z = 0x1234_5678_u64;
    for round in 0..3000u64 {
        z = z
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let len = (z >> 40) as usize % 40;
        let mut bytes: Vec<u8> = (0..len).map(|i| (z >> (i % 56)) as u8).collect();
        if let Some(b) = bytes.first_mut() {
            *b = (z >> 8) as u8 % 10; // mostly real kinds
        }
        let to = if round % 2 == 0 { host } else { client };
        let delivery = if round % 3 == 0 {
            Delivery::Reliable
        } else {
            Delivery::Unreliable
        };
        let _ = stranger.send(to, delivery, (round % 2) as u8, &bytes);
        let _ = s.peers[1].t.send(host, delivery, (round % 2) as u8, &bytes);
        stranger.poll(s.net.now());
        s.step(200);
    }
    s.finish(200);
}
