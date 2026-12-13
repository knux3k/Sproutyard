//! Hostile input for the network readers (TLS-8, decision 0642): snapshots, desync bundles,
//! raw datagrams into the reliability layer, and session messages into a lockstep host and
//! client. Nothing a peer sends may panic or make us keep unbounded memory.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

use engine_net::desync::TickRow;
use engine_net::sim::{decode_snapshot, encode_snapshot};
use engine_net::transport::{NetError, Packet, TransportStats};
use engine_net::{Client, Delivery, DesyncBundle, Endpoint, Frame, Host, LockstepConfig, PeerId, Transport};
use std::collections::VecDeque;

/// A transport that records what is sent and hands out what a test queues.
#[derive(Default)]
struct Mock {
    sent: Vec<(PeerId, Delivery, u8, Vec<u8>)>,
    inbox: VecDeque<Packet>,
}

impl Transport for Mock {
    fn local(&self) -> PeerId {
        PeerId(1)
    }
    fn send(&mut self, to: PeerId, d: Delivery, ch: u8, data: &[u8]) -> Result<(), NetError> {
        self.sent.push((to, d, ch, data.to_vec()));
        Ok(())
    }
    fn poll(&mut self, _now: u64) {}
    fn receive(&mut self) -> Option<Packet> {
        self.inbox.pop_front()
    }
    fn stats(&self) -> TransportStats {
        TransportStats::default()
    }
}

fn cfg() -> LockstepConfig {
    LockstepConfig {
        actions: vec!["fire".into(), "jump".into()],
        ..LockstepConfig::default()
    }
}

#[test]
fn snapshots_round_trip_and_never_panic() {
    let mut sim = engine_core::Sim::from_text(
        include_str!("../../../examples/drift.scene.json"),
        None,
        engine_core::default_registry(),
        1,
    )
    .unwrap();
    let bytes = encode_snapshot(&mut sim);
    let snap = decode_snapshot(&bytes, &[]).expect("a snapshot reads back");
    assert_eq!(snap.tick, sim.tick());
    hostile::run("net-snapshot", &[bytes], 1 << 16, |b| {
        let _ = decode_snapshot(b, &["a", "b"]);
    });
}

fn bundle() -> DesyncBundle {
    DesyncBundle {
        slot: 1,
        agreed_tick: 60,
        tick: 120,
        hash: "ab".repeat(32),
        replayed_same: true,
        actions: vec!["fire".into()],
        agreed: vec![1, 2, 3],
        state: vec![4, 5],
        frames: vec![Frame {
            tick: 61,
            roster: vec![],
            inputs: vec![(0, 0, 1.0)],
        }],
        types: vec!["Position".into()],
        rows: vec![TickRow {
            tick: 61,
            hashes: vec![1],
        }],
    }
}

#[test]
fn desync_bundles_round_trip_and_never_panic() {
    let b = bundle();
    let bytes = b.encode();
    assert_eq!(DesyncBundle::decode(&bytes).unwrap(), b);
    hostile::run("net-desync-bundle", &[bytes], 1 << 16, |b| {
        let _ = DesyncBundle::decode(b);
    });
}

/// A datagram backend that hands out the bytes a test queues.
struct Feed {
    inbox: VecDeque<(PeerId, Vec<u8>)>,
    sent: Vec<Vec<u8>>,
}

impl engine_net::transport::Datagram for Feed {
    fn local(&self) -> PeerId {
        PeerId(1)
    }
    fn send_to(&mut self, _to: PeerId, bytes: &[u8]) -> Result<(), NetError> {
        self.sent.push(bytes.to_vec());
        Ok(())
    }
    fn recv_from(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.inbox.pop_front()
    }
}

/// Real datagrams: one unreliable, and a reliable message in several fragments.
fn datagrams() -> Vec<Vec<u8>> {
    let mut a = Endpoint::new(Feed {
        inbox: VecDeque::new(),
        sent: Vec::new(),
    });
    a.send(PeerId(2), Delivery::Unreliable, 3, b"hello").unwrap();
    a.send(PeerId(2), Delivery::Reliable, 2, &vec![7u8; 3000])
        .unwrap();
    a.poll(1_000);
    a.socket().sent.clone()
}

#[test]
fn raw_datagrams_never_panic_the_reliability_layer() {
    let corpus = datagrams();
    assert!(
        corpus.len() >= 3,
        "the seed has an unreliable datagram and fragments"
    );
    // One endpoint for the whole run: state kept across cases is what a long session has.
    let mut ep = Endpoint::new(Feed {
        inbox: VecDeque::new(),
        sent: Vec::new(),
    });
    ep.set_max_message(64 * 1024);
    let mut now = 0u64;
    hostile::run("net-datagram", &corpus, 2048, |b| {
        now += 10_000;
        ep.socket_mut()
            .inbox
            .push_back((PeerId(2 + (b.len() as u64 % 3)), b.to_vec()));
        ep.poll(now);
        while ep.receive().is_some() {}
        ep.socket_mut().sent.clear();
        // The endpoint keeps no more than its stated limits per peer.
        assert!(ep.pending_reliable(PeerId(2)) < 100_000);
    });
}

/// One message: how it was sent, on which channel, and its bytes.
type Message = (Delivery, u8, Vec<u8>);

/// Session messages as a real host and client send them.
fn session_messages() -> (Vec<Message>, Vec<Message>) {
    let mut to_host = Mock::default();
    let mut client = Client::new(cfg(), PeerId(1));
    client.flush(&mut to_host);
    client.poll(&mut to_host, 1_000);
    let mut to_client = Mock::default();
    let mut host = Host::new(cfg(), PeerId(1), 0, &[PeerId(2)]);
    host.poll(&mut to_client, 1_000);
    host.next_frame();
    host.flush(&mut to_client);
    let pick = |m: &Mock| m.sent.iter().map(|(_, d, c, b)| (*d, *c, b.clone())).collect();
    (pick(&to_host), pick(&to_client))
}

fn packet(from: u64, (d, c, data): Message) -> Packet {
    Packet {
        from: PeerId(from),
        channel: c,
        delivery: d,
        data,
    }
}

#[test]
fn session_messages_never_panic_a_host() {
    let (from_client, _) = session_messages();
    assert!(!from_client.is_empty(), "a client says hello");
    let corpus: Vec<Vec<u8>> = from_client.iter().map(|m| m.2.clone()).collect();
    let chans: Vec<(Delivery, u8)> = from_client.iter().map(|m| (m.0, m.1)).collect();
    let mut host = Host::new(cfg(), PeerId(1), 0, &[PeerId(2)]);
    let mut t = Mock::default();
    let mut now = 0u64;
    hostile::run("net-host-messages", &corpus, 4096, |b| {
        now += 16_000;
        let (d, c) = chans[b.len() % chans.len()];
        // A known peer, and one that never joined.
        t.inbox.push_back(packet(2, (d, c, b.to_vec())));
        t.inbox.push_back(packet(9, (d, c, b.to_vec())));
        host.poll(&mut t, now);
        host.next_frame();
        while host.event().is_some() {}
        t.sent.clear();
    });
}

#[test]
fn session_messages_never_panic_a_client() {
    let (_, from_host) = session_messages();
    assert!(!from_host.is_empty(), "a host sends frames");
    let corpus: Vec<Vec<u8>> = from_host.iter().map(|m| m.2.clone()).collect();
    let chans: Vec<(Delivery, u8)> = from_host.iter().map(|m| (m.0, m.1)).collect();
    let mut client = Client::new(cfg(), PeerId(1));
    let mut t = Mock::default();
    let mut now = 0u64;
    hostile::run("net-client-messages", &corpus, 4096, |b| {
        now += 16_000;
        let (d, c) = chans[b.len() % chans.len()];
        t.inbox.push_back(packet(1, (d, c, b.to_vec())));
        t.inbox.push_back(packet(5, (d, c, b.to_vec())));
        client.poll(&mut t, now);
        while client.next_frame().is_some() {}
        while client.event().is_some() {}
        assert!(
            client.buffered() < 100_000,
            "frames kept from a peer stay bounded"
        );
        t.sent.clear();
    });
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// Found by the run (decision 0642): a frames message whose first tick is near `u64::MAX`
/// overflowed `first + i` in the client.
#[test]
fn frames_from_the_end_of_time_are_dropped() {
    let mut client = Client::new(cfg(), PeerId(1));
    let mut t = Mock::default();
    let data = unhex("01000000ffffffffffffffffffffff000000000000000000010000000000000000");
    t.inbox.push_back(packet(1, (Delivery::Unreliable, 0, data)));
    client.poll(&mut t, 16_000);
    assert!(client.next_frame().is_none());
}
