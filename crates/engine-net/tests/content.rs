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

/// One client against a host, each with a build tag and content: what the client heard
/// (`theirs`, `reason`) when refused, `None` when welcomed.
fn tagged(host: (&str, &str), client: (&str, &str)) -> Option<(String, String)> {
    let with = |(build, content): (&str, &str)| LockstepConfig {
        build: build.into(),
        ..cfg(content)
    };
    let net = LoopbackNet::new(5, LinkConditions::default());
    let mut ht: Endpoint<LoopbackSocket> = Endpoint::new(net.endpoint());
    let mut h = Host::new(with(host), ht.local(), 0, &[]);
    let mut ct: Endpoint<LoopbackSocket> = Endpoint::new(net.endpoint());
    let mut c = Client::new(with(client), ht.local());
    let mut heard = None;
    for _ in 0..60u64 {
        net.advance(STEP);
        let now = net.now();
        h.poll(&mut ht, now);
        let _ = h.next_frame();
        h.flush(&mut ht);
        while h.event().is_some() {}
        c.poll(&mut ct, now);
        c.flush(&mut ct);
        while let Some(e) = c.event() {
            if let SessionEvent::Refused { theirs, reason, .. } = e {
                heard = Some((theirs, reason));
            }
        }
    }
    heard
}

/// The build tag (decision 0618) and the content share the end of a `HELLO`: each is read as
/// itself, with or without the other.
#[test]
fn a_build_tag_and_a_mod_set_are_told_apart() {
    let other = engine_net::lockstep::OTHER_CONTENT.to_string();
    assert_eq!(tagged(("demo", "mods1:aa"), ("demo", "mods1:aa")), None);
    assert_eq!(tagged(("", "mods1:aa"), ("", "mods1:aa")), None);
    // Same variant, other mods: the reason says so.
    assert_eq!(
        tagged(("demo", "mods1:aa"), ("demo", "mods1:bb")),
        Some(("demo".into(), other.clone()))
    );
    assert_eq!(
        tagged(("demo", ""), ("demo", "mods1:bb")),
        Some(("demo".into(), other.clone()))
    );
    assert_eq!(tagged(("", "mods1:aa"), ("", "")), Some((String::new(), other)));
    // Another variant: refused for the build, whatever the mods; a mod set's id is never
    // taken for a tag.
    assert_eq!(
        tagged(("demo", "mods1:aa"), ("release", "mods1:aa")),
        Some(("demo".into(), String::new()))
    );
    assert_eq!(
        tagged(("mods1:aa", ""), ("", "mods1:aa")),
        Some(("mods1:aa".into(), String::new()))
    );
}
