//! What one player can do to the others (decision 0775): inputs that are no numbers, more
//! changes than a datagram holds, and leaving, crashing and coming back at the same address.

use engine_core::Sim;
use engine_core::module::Module;
use engine_input::InputModule;
use engine_net::sim::{apply_frame, encode_snapshot};
use engine_net::*;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

type End = Endpoint<LoopbackSocket>;

fn sim() -> Sim {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).unwrap();
    let modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    Sim::with_modules(&text, None, 1, Arc::new(modules), root).unwrap()
}

fn cfg(actions: usize) -> LockstepConfig {
    LockstepConfig {
        actions: (0..actions).map(|i| format!("a{i}")).collect(),
        ..Default::default()
    }
}

/// A host with its simulation, and clients that come and go; each has its frames run.
struct Rig {
    net: LoopbackNet,
    cfg: LockstepConfig,
    host_end: End,
    host: Host,
    sim: Sim,
    clients: Vec<(End, Option<Client>)>,
    ran: Vec<u32>,
    welcomed: Vec<u32>,
}

impl Rig {
    fn new(cfg: LockstepConfig, clients: usize) -> Self {
        let net = LoopbackNet::new(1, LinkConditions::default());
        let host_end = Endpoint::new(net.endpoint());
        let id = host_end.local();
        Self {
            host: Host::new(cfg.clone(), id, 0, &[]),
            sim: sim(),
            clients: (0..clients)
                .map(|_| (Endpoint::new(net.endpoint()), Some(Client::new(cfg.clone(), id))))
                .collect(),
            ran: vec![0; clients],
            welcomed: vec![0; clients],
            net,
            cfg,
            host_end,
        }
    }

    fn step(&mut self, ticks: u32) {
        for _ in 0..ticks {
            self.net.advance(16_667);
            let now = self.net.now();
            self.host.poll(&mut self.host_end, now);
            let frame = self.host.next_frame();
            apply_frame(&mut self.sim, &self.cfg, &frame).expect("every frame can be applied");
            self.sim.step();
            if self.host.needs_snapshot() {
                let bytes = encode_snapshot(&mut self.sim);
                self.host.provide_snapshot(&bytes);
            }
            self.host.flush(&mut self.host_end);
            for (k, (end, client)) in self.clients.iter_mut().enumerate() {
                let Some(c) = client else { continue };
                c.poll(end, now);
                while let Some(e) = c.event() {
                    self.welcomed[k] += u32::from(matches!(e, SessionEvent::Welcomed { .. }));
                }
                while c.next_frame().is_some() {
                    self.ran[k] += 1;
                }
                c.flush(end);
            }
        }
    }

    /// Client `k` starts again: `end` is its new endpoint, or `None` to keep the one it has.
    fn start_again(&mut self, k: usize, end: Option<End>) {
        if let Some(end) = end {
            self.clients[k].0 = end;
        }
        self.clients[k].1 = Some(Client::new(self.cfg.clone(), self.host_end.local()));
        self.ran[k] = 0;
        self.welcomed[k] = 0;
    }

    fn plays(&mut self, k: usize) {
        self.step(300);
        assert_eq!(self.welcomed[k], 1, "client {k} is welcomed once");
        assert!(self.ran[k] > 200, "client {k} ran {} of 300 frames", self.ran[k]);
    }
}

fn set(rig: &mut Rig, k: usize, actions: usize, v: f32) {
    let values: BTreeMap<_, _> = (0..actions).map(|a| (format!("a{a}"), v)).collect();
    if let Some(c) = rig.clients[k].1.as_mut() {
        c.set_local(&values);
    }
}

#[test]
fn an_input_that_is_no_number_stops_nobody() {
    let mut rig = Rig::new(cfg(2), 2);
    rig.step(60);
    // By hand, since a client of this engine does not send it: needed, first, one batch of
    // four changes (a NaN, an infinity, an action nobody has, and a real one).
    let mut m = vec![2u8];
    m.extend(0u64.to_le_bytes());
    m.extend(0u32.to_le_bytes());
    m.extend(1u16.to_le_bytes());
    m.extend(4u16.to_le_bytes());
    for (a, v) in [(0u16, f32::NAN), (0, f32::INFINITY), (900, 1.0), (1, 0.5)] {
        m.extend(a.to_le_bytes());
        m.extend(v.to_le_bytes());
    }
    let host = rig.host_end.local();
    rig.clients[0].0.send(host, Delivery::Unreliable, 0, &m).unwrap();
    rig.step(120);
    assert!(rig.ran[1] > 150, "the other client ran {} frames", rig.ran[1]);
    let slot = rig.clients[0].1.as_ref().and_then(Client::slot).unwrap();
    let actions = rig.sim.world.resource::<engine_core::actions::ActionState>();
    assert_eq!(
        actions.value(&player_action(slot, "a1")),
        0.5,
        "the good one counts"
    );
}

#[test]
fn more_changes_than_a_datagram_holds_reach_everyone() {
    // The last is a burst: a player's inputs leave at one datagram a tick.
    for (actions, ticks) in [(100, 120), (170, 120), (600, 10)] {
        let mut rig = Rig::new(cfg(actions), 2);
        rig.step(120);
        let before = rig.ran[1];
        // Every action of both players on every one of these ticks.
        for i in 0..ticks {
            set(&mut rig, 0, actions, (i % 7) as f32);
            set(&mut rig, 1, actions, (i % 5) as f32);
            rig.step(1);
        }
        rig.step(300 - ticks);
        assert!(
            rig.ran[1] > before + 280,
            "{actions} actions: ran {} of 300 frames",
            rig.ran[1] - before
        );
        let slot = rig.clients[0].1.as_ref().and_then(Client::slot).unwrap();
        let state = rig.sim.world.resource::<engine_core::actions::ActionState>();
        let last = player_action(slot, &format!("a{}", actions - 1));
        assert_eq!(
            state.value(&last),
            ((ticks - 1) % 7) as f32,
            "{actions} actions: the last value"
        );
    }
}

#[test]
fn a_player_who_said_goodbye_can_be_followed_by_another_at_its_address() {
    let mut rig = Rig::new(cfg(2), 2);
    rig.step(60);
    if let Some(c) = rig.clients[0].1.as_mut() {
        c.leave();
    }
    rig.step(5);
    // A new process at the same address: an endpoint that knows nothing.
    let again = Endpoint::new(rig.net.reopen(rig.clients[0].0.local()));
    rig.start_again(0, Some(again));
    rig.plays(0);
    assert_eq!(rig.host.slots().len(), 3);
}

#[test]
fn a_game_that_crashed_and_started_again_gets_back_in() {
    for grace in [0, 20_000_000] {
        let mut rig = Rig::new(
            LockstepConfig {
                rejoin_grace_us: grace,
                ..cfg(2)
            },
            2,
        );
        rig.step(60);
        let slot = rig.clients[0].1.as_ref().and_then(Client::slot);
        rig.clients[0].1 = None;
        rig.step(10);
        let again = Endpoint::new(rig.net.reopen(rig.clients[0].0.local()));
        rig.start_again(0, Some(again));
        rig.plays(0);
        assert_eq!(rig.host.slots().len(), 3, "the old player is gone");
        assert_eq!(rig.clients[0].1.as_ref().and_then(Client::slot), slot);
    }
}

#[test]
fn a_client_can_start_again_on_the_endpoint_it_has() {
    let mut rig = Rig::new(cfg(2), 2);
    rig.step(60);
    for _ in 0..3 {
        if let Some(c) = rig.clients[0].1.as_mut() {
            c.leave();
        }
        rig.step(30);
        rig.start_again(0, None);
        rig.plays(0);
    }
}

#[test]
fn a_hosted_guest_can_leave_and_come_back() {
    let net = LoopbackNet::new(4, LinkConditions::default());
    let (mut ht, mut gt) = (Endpoint::new(net.endpoint()), Endpoint::new(net.endpoint()));
    let mut host = HostedHost::new(HostedConfig::default());
    for round in 0..3 {
        let mut guest = HostedGuest::new(HostedConfig::default(), ht.local());
        let mut joined = false;
        for _ in 0..120 {
            net.advance(16_667);
            ht.poll(net.now());
            gt.poll(net.now());
            host.poll(&mut ht, net.now());
            guest.poll(&mut gt, net.now());
            while let Some(e) = guest.event() {
                joined |= matches!(e, HostedEvent::Joined { .. });
            }
            while host.event().is_some() {}
        }
        assert!(joined && host.guest_count() == 1, "round {round}");
        guest.leave(&mut gt);
        for _ in 0..30 {
            net.advance(16_667);
            ht.poll(net.now());
            gt.poll(net.now());
            host.poll(&mut ht, net.now());
        }
        assert_eq!(host.guest_count(), 0, "round {round}");
    }
}
