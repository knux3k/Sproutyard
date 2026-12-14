//! Hostile input for the by-code readers (TLS-8 rule of the network area): relay messages into
//! the relay, peer packets and relay answers into a player's link, join codes typed by
//! anyone. Nothing may panic, and nothing may make either side keep unbounded memory.
#[path = "../../../tools/hostile/hostile.rs"]
mod hostile;

use engine_net::code_link::{CodeLink, KeySource, LinkState};
use engine_net::meet::{FromRelay, JoinCode, MemberAddr, PeerHeader, ToRelay, kind};
use engine_net::nat::{NatNet, v4};
use engine_net::{Datagram, Micros, PeerId};
use engine_relay::{Relay, RelayConfig};

fn relay_corpus() -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let msgs = [
        ToRelay::Open {
            tag: 1,
            local: PeerId(2),
            max_members: 4,
        },
        ToRelay::Join {
            room: 5,
            tag: 1,
            local: PeerId(3),
        },
        ToRelay::Keep { room: 5, token: 9 },
        ToRelay::Send {
            room: 5,
            token: 9,
            to: 1,
            payload: &[kind::SEALED, 1, 5, 0, 0, 0, 0, 1, 9, 9],
        },
        ToRelay::Leave { room: 5, token: 9 },
    ];
    for m in &msgs {
        let mut b = Vec::new();
        m.encode(&mut b);
        out.push(b);
    }
    out
}

#[test]
fn relay_messages_never_panic_the_relay() {
    let net = NatNet::new();
    let mut sock = net.public(v4(198, 51, 100, 7, 3478));
    let mut relay = Relay::new(RelayConfig::default(), [1; 32]);
    let mut now: Micros = 0;
    let mut n: u64 = 0;
    hostile::run("relay-in", &relay_corpus(), 1500, |b| {
        n += 1;
        now += 1_000;
        // A few senders, so rooms, joins and sends meet each other.
        let from = v4(203, 0, 113, (n % 7) as u8 + 1, 5000);
        relay.handle(now, from, b, &mut sock);
        relay.sweep(now, &mut sock);
        while sock.recv_from().is_some() {}
    });
    assert!(relay.memory_bytes() < 4 << 20, "{} bytes", relay.memory_bytes());
}

#[test]
fn relay_answers_and_peer_packets_never_panic_a_player() {
    let net = NatNet::new();
    let relay_addr = v4(198, 51, 100, 7, 3478);
    let mut relay_sock = net.public(relay_addr);
    let mut relay = Relay::new(RelayConfig::default(), [1; 32]);
    let mut host = CodeLink::host(
        net.public(v4(203, 0, 113, 1, 5000)),
        relay_addr,
        4,
        KeySource::new([2; 32]),
    );
    let mut now: Micros = 0;
    while host.state() != LinkState::Ready {
        now += 20_000;
        host.tick(now);
        relay.poll(now, &mut relay_sock, 64);
    }
    let room = host.code().map(|c| c.room).unwrap_or(0);
    // A hostile sender with a public address, and the relay's own address forged.
    let mut evil = net.public(v4(203, 0, 113, 66, 5000));
    let mut forged = Vec::new();
    for m in [
        FromRelay::Peer(MemberAddr {
            member: 3,
            public: PeerId(1),
            local: PeerId(2),
        }),
        FromRelay::Data {
            from: 1,
            payload: &[kind::HELLO, 1, 0, 0, 0, 0, 1, 0],
        },
        FromRelay::Gone { member: 1 },
    ] {
        let mut b = Vec::new();
        m.encode(&mut b);
        forged.push(b);
    }
    let mut corpus = forged;
    for k in [kind::HELLO, kind::WELCOME, kind::SEALED] {
        let mut b = Vec::new();
        PeerHeader {
            kind: k,
            room,
            from: 1,
            to: 0,
        }
        .write(&mut b);
        b.extend_from_slice(&[7; 56]);
        corpus.push(b);
    }
    let host_addr = host.socket().local();
    let mut n: u64 = 0;
    hostile::run("link-in", &corpus, 1500, |b| {
        n += 1;
        now += 1_000;
        if n.is_multiple_of(2) {
            let _ = evil.send_to(host_addr, b);
        } else {
            // Straight into the host's inbox as if from the relay.
            let _ = relay_sock.send_to(host_addr, b);
        }
        host.tick(now);
        while host.recv_from().is_some() {}
        while evil.recv_from().is_some() {}
    });
    // Bounded: at most 15 others, whatever was claimed.
    assert!(host.peers().len() <= 15);
}

#[test]
fn typed_codes_never_panic() {
    let seed = JoinCode::new(77, 12345).to_string().into_bytes();
    hostile::run("join-code", &[seed], 64, |b| {
        let _ = JoinCode::parse(&String::from_utf8_lossy(b));
    });
}
