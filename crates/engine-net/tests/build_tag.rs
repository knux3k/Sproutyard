//! Peers of different builds (a game's variants, decision 0618): the host refuses a join
//! whose build tag differs from its own, the client hears whose it was, and equal tags
//! (or none on both sides, as before) join as usual.

use engine_net::{
    Client, Endpoint, Host, LinkConditions, LockstepConfig, LoopbackNet, SessionEvent, Transport,
};

fn cfg(build: &str) -> LockstepConfig {
    LockstepConfig {
        actions: vec!["move_x".into()],
        build: build.into(),
        ..LockstepConfig::default()
    }
}

/// Runs a host and one client for a while; returns the events each saw.
fn session(host_build: &str, client_build: &str, watcher: bool) -> (Vec<SessionEvent>, Vec<SessionEvent>) {
    let net = LoopbackNet::new(1, LinkConditions::default());
    let mut ht = Endpoint::new(net.endpoint());
    let mut ct = Endpoint::new(net.endpoint());
    // Nobody is named at the start: every client joins by saying hello (late join).
    let mut host = Host::new(cfg(host_build), ht.local(), 0, &[]);
    let mut client = if watcher {
        Client::watching(cfg(client_build), ht.local())
    } else {
        Client::new(cfg(client_build), ht.local())
    };
    let (mut he, mut ce) = (Vec::new(), Vec::new());
    for _ in 0..120 {
        net.advance(16_000);
        let now = net.now();
        host.poll(&mut ht, now);
        host.next_frame();
        if host.needs_snapshot() {
            host.provide_snapshot(b"state");
        }
        host.flush(&mut ht);
        client.poll(&mut ct, now);
        while client.next_frame().is_some() {}
        client.flush(&mut ct);
        while let Some(e) = host.event() {
            he.push(e);
        }
        while let Some(e) = client.event() {
            ce.push(e);
        }
    }
    (he, ce)
}

fn refused(events: &[SessionEvent]) -> Vec<String> {
    events
        .iter()
        .filter_map(|e| match e {
            SessionEvent::Refused { theirs, .. } => Some(theirs.clone()),
            _ => None,
        })
        .collect()
}

fn welcomed(events: &[SessionEvent]) -> bool {
    events.iter().any(|e| matches!(e, SessionEvent::Welcomed { .. }))
}

#[test]
fn different_variants_refuse_each_other() {
    let (host, client) = session("release", "demo", false);
    assert_eq!(refused(&host), ["demo"], "the host names the client's variant");
    assert_eq!(refused(&client), ["release"], "the client hears the host's");
    assert!(!welcomed(&client));
    assert!(
        !client.iter().any(|e| matches!(e, SessionEvent::HostLost)),
        "no time-out after a refusal"
    );
}

#[test]
fn a_tagged_host_refuses_an_untagged_peer_and_the_reverse() {
    assert_eq!(refused(&session("demo", "", false).0), [""]);
    assert_eq!(refused(&session("", "demo", false).0), ["demo"]);
}

#[test]
fn a_watcher_of_another_variant_is_refused_too() {
    let (host, client) = session("release", "demo", true);
    assert_eq!(refused(&host), ["demo"]);
    assert!(!welcomed(&client));
}

#[test]
fn the_same_variant_joins_and_so_do_peers_without_tags() {
    for tag in ["", "demo"] {
        let (host, client) = session(tag, tag, false);
        assert!(refused(&host).is_empty() && refused(&client).is_empty());
        assert!(welcomed(&client), "tag `{tag}` joins");
    }
}
