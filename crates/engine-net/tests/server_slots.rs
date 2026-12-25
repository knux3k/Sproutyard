//! A host that holds no slot (decision 0811): a dedicated server whose slots all go to
//! players. Whole sessions over the loopback network, and the protocol on its own for the
//! roster and a full session.

use engine_core::Sim;
use engine_core::module::Module;
use engine_input::InputModule;
use engine_net::lockstep::{SESSION_FULL, WATCHER_SLOT};
use engine_net::{
    Client, Endpoint, Host, LinkConditions, LockstepConfig, LoopbackNet, NetModule, SessionEvent,
    SimulateOptions, Transport, simulate,
};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

fn make(seed: u64) -> Result<Sim, String> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples");
    let text = std::fs::read_to_string(root.join("drift.scene.json")).map_err(|e| e.to_string())?;
    let modules: Vec<Box<dyn Module>> = vec![Box::new(InputModule), Box::new(NetModule)];
    Sim::with_modules(&text, Some("drift.scene.json"), seed, Arc::new(modules), root)
        .map_err(|e| e.to_string())
}

fn bad_link() -> LinkConditions {
    LinkConditions {
        latency_ms: 80.0,
        jitter_ms: 20.0,
        loss: 0.05,
        duplicate: 0.01,
    }
}

#[test]
fn eight_players_beside_a_host_that_does_not_play() {
    let opts = SimulateOptions {
        players: 8,
        host_plays: false,
        ticks: 600,
        seed: 3,
        link: bad_link(),
        hash_interval: 30,
        input_change: 0.1,
        late_join_at: None,
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert!(r.desyncs.is_empty());
    let mut slots: Vec<u8> = r.peers.iter().map(|p| p.slot).collect();
    slots.sort_unstable();
    assert_eq!(slots, (0..8).collect::<Vec<u8>>(), "every slot is a player's");
    assert!(r.hash_checks >= 8 * (600 / 30 - 2));
    assert_eq!(simulate(&opts, &make).unwrap(), r, "same run, byte for byte");
}

#[test]
fn a_freed_slot_takes_a_late_joiner_beside_a_server() {
    let opts = SimulateOptions {
        players: 8,
        host_plays: false,
        ticks: 600,
        seed: 4,
        link: bad_link(),
        hash_interval: 30,
        drop_slot: Some(3),
        drop_at: Some(100),
        late_join_at: Some(400),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    let joined = r.peers.last().unwrap();
    assert_eq!(joined.final_hash.as_deref(), Some(r.host_hash.as_str()));
    assert_eq!(joined.slot, 3, "the only free slot");
}

#[test]
fn a_server_that_falls_silent_hands_over_to_the_lowest_player() {
    let opts = SimulateOptions {
        players: 3,
        host_plays: false,
        ticks: 900,
        seed: 21,
        link: bad_link(),
        hash_interval: 30,
        host_drop_at: Some(300),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.migrations.len(), 1, "{r:#?}");
    assert_eq!(r.migrations[0].0, 0, "slot 0 is a player's and takes over");
    let finished: Vec<u8> = r
        .peers
        .iter()
        .filter(|p| p.final_hash.is_some())
        .map(|p| p.slot)
        .collect();
    assert_eq!(finished, vec![1, 2]);
    assert!(
        r.peers
            .iter()
            .any(|p| p.slot == WATCHER_SLOT && p.final_hash.is_none())
    );
}

#[test]
fn rollback_refuses_a_host_that_does_not_play() {
    let opts = SimulateOptions {
        host_plays: false,
        mode: engine_net::NetMode::Rollback,
        ..SimulateOptions::default()
    };
    assert!(simulate(&opts, &make).is_err());
}

/// What each client heard in two seconds of a session with `clients` clients, and the
/// host's roster.
fn gather(host_plays: bool, clients: usize) -> (Vec<Option<Result<u8, String>>>, Host, engine_net::PeerId) {
    let net = LoopbackNet::new(7, LinkConditions::default());
    let cfg = LockstepConfig {
        actions: vec!["fire".into()],
        host_plays,
        ..LockstepConfig::default()
    };
    let mut ht = Endpoint::new(net.endpoint());
    let mut host = Host::new(cfg.clone(), ht.local(), 0, &[]);
    let mut cs: Vec<_> = (0..clients)
        .map(|_| {
            let t = Endpoint::new(net.endpoint());
            let c = Client::new(cfg.clone(), ht.local());
            (t, c, None)
        })
        .collect();
    for _ in 0..120 {
        net.advance(16_667);
        let now = net.now();
        host.poll(&mut ht, now);
        host.set_local(&BTreeMap::from([("fire".to_string(), 1.0)]));
        host.next_frame();
        if host.needs_snapshot() {
            host.provide_snapshot(b"state");
        }
        host.flush(&mut ht);
        while host.event().is_some() {}
        for (t, c, heard) in &mut cs {
            c.poll(t, now);
            while let Some(e) = c.event() {
                match e {
                    SessionEvent::Welcomed { slot, .. } => *heard = Some(Ok(slot)),
                    SessionEvent::Refused { reason, .. } => *heard = Some(Err(reason)),
                    _ => {}
                }
            }
            while c.next_frame().is_some() {}
            c.flush(t);
        }
    }
    let local = ht.local();
    (cs.into_iter().map(|(_, _, h)| h).collect(), host, local)
}

#[test]
fn a_ninth_player_is_told_the_session_is_full() {
    let (heard, host, local) = gather(false, 9);
    assert!(!host.plays());
    assert_eq!(host.local_slot(), WATCHER_SLOT);
    assert_eq!(host.remote_players(), 8);
    assert_eq!(
        host.slots().keys().copied().collect::<Vec<u8>>(),
        (0..8).collect::<Vec<u8>>()
    );
    assert!(
        !host.slots().values().any(|p| *p == local),
        "the host is in no slot"
    );
    let welcomed = heard.iter().filter(|h| matches!(h, Some(Ok(_)))).count();
    let refused: Vec<_> = heard.iter().filter_map(|h| h.as_ref()?.as_ref().err()).collect();
    assert_eq!(welcomed, 8, "{heard:?}");
    assert_eq!(refused, vec![SESSION_FULL]);
}

#[test]
fn a_host_that_plays_keeps_slot_zero_and_takes_seven() {
    let (heard, host, local) = gather(true, 8);
    assert_eq!(host.slots().get(&0), Some(&local));
    assert!(host.plays());
    assert_eq!(host.local_slot(), 0);
    assert_eq!(host.remote_players(), 7);
    let slots: Vec<u8> = heard
        .iter()
        .filter_map(|h| h.as_ref()?.as_ref().ok().copied())
        .collect();
    assert!(!slots.contains(&0));
    assert_eq!(slots.len(), 7);
    assert_eq!(heard.iter().filter(|h| matches!(h, Some(Err(_)))).count(), 1);
}

#[test]
fn a_player_rejoins_its_slot_beside_a_server() {
    let opts = SimulateOptions {
        players: 8,
        host_plays: false,
        ticks: 900,
        seed: 8,
        link: bad_link(),
        hash_interval: 30,
        drop_slot: Some(5),
        drop_at: Some(200),
        rejoin_at: Some(500),
        ..SimulateOptions::default()
    };
    let r = simulate(&opts, &make).unwrap();
    assert!(r.all_equal, "{r:#?}");
    assert_eq!(r.rejoined_slot, Some(5), "its own slot back, with its token");
}
