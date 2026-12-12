//! Peers with another mod set are refused (decision 0620, roadmap package SHP-7): the content
//! id travels in the lockstep `HELLO`, and a host whose own differs answers `REFUSE`.

use engine_net::{
    Client, Endpoint, Host, LinkConditions, LockstepConfig, LoopbackNet, LoopbackSocket, PeerId,
    SessionEvent, Transport,
};

const STEP: u64 = 16_667;

fn cfg(content: &str) -> LockstepConfig {
    LockstepConfig {
        actions: vec!["jump".into()],
        content: content.into(),
        ..LockstepConfig::default()
    }
}

/// What each client heard after a second of a session with a host of `host_content`:
/// `Some(true)` welcomed, `Some(false)` refused, `None` nothing; and the host's slots.
fn session(host_content: &str, clients: &[&str], watcher: Option<&str>) -> (Vec<Option<bool>>, usize, usize) {
    let net = LoopbackNet::new(3, LinkConditions::default());
    let mut ht: Endpoint<LoopbackSocket> = Endpoint::new(net.endpoint());
    let mut host = Host::new(cfg(host_content), ht.local(), 0, &[]);
    let host_id: PeerId = ht.local();
    let mut peers: Vec<(Endpoint<LoopbackSocket>, Client)> = clients
        .iter()
        .map(|c| (Endpoint::new(net.endpoint()), Client::new(cfg(c), host_id)))
        .collect();
    if let Some(w) = watcher {
        peers.push((Endpoint::new(net.endpoint()), Client::watching(cfg(w), host_id)));
    }
    let mut heard = vec![None; peers.len()];
    let mut host_refused = 0;
    for _ in 0..60u64 {
        net.advance(STEP);
        let now = net.now();
        host.poll(&mut ht, now);
        let _ = host.next_frame();
        if host.needs_snapshot() {
            host.provide_snapshot(b"snapshot");
        }
        host.flush(&mut ht);
        while let Some(e) = host.event() {
            if matches!(e, SessionEvent::Refused { .. }) {
                host_refused += 1;
            }
        }
        for (i, (t, c)) in peers.iter_mut().enumerate() {
            c.poll(t, now);
            c.flush(t);
            while let Some(e) = c.event() {
                match e {
                    SessionEvent::Welcomed { .. } => heard[i] = Some(true),
                    SessionEvent::Refused { reason, .. } => {
                        assert_eq!(reason, engine_net::lockstep::OTHER_CONTENT);
                        heard[i] = Some(false);
                    }
                    _ => {}
                }
            }
        }
    }
    (heard, host.slots().len(), host_refused)
}

#[test]
fn peers_with_another_mod_set_are_refused() {
    let (heard, slots, refused) = session("mods1:aa", &["mods1:aa", "mods1:bb", ""], Some("mods1:bb"));
    assert_eq!(heard, vec![Some(true), Some(false), Some(false), Some(false)]);
    assert_eq!(slots, 2, "the host and the one client with the same mods");
    assert_eq!(refused, 3);
    // A host without mods refuses a client with mods, and takes one without.
    let (heard, slots, _) = session("", &["", "mods1:aa"], None);
    assert_eq!(heard, vec![Some(true), Some(false)]);
    assert_eq!(slots, 2);
}

#[test]
fn games_without_mods_join_as_before() {
    let (heard, slots, refused) = session("", &["", ""], Some(""));
    assert_eq!(heard, vec![Some(true); 3]);
    assert_eq!((slots, refused), (3, 0));
}
