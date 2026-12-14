//! NET-4 proofs in one process (decisions 0570, 0571): two players connect by join code
//! through simulated home routers, directly where the routers allow it and through the relay
//! otherwise; tampered and forged packets are dropped; the handshake is the Noise protocol
//! byte for byte (checked against the `snow` crate).

use engine_net::code_link::{CodeLink, KeySource, LinkState, Path};
use engine_net::meet::{JoinCode, MAX_PAYLOAD};
use engine_net::nat::{NatKind, NatNet, NatSocket, v4};
use engine_net::noise::{Initiator, Responder};
use engine_net::{Datagram, Delivery, Endpoint, Micros, PeerId, Transport};
use engine_relay::{Relay, RelayConfig};
use std::net::Ipv4Addr;

const STEP: Micros = 20_000;

struct World {
    net: NatNet,
    relay: Relay,
    relay_sock: NatSocket,
    relay_addr: PeerId,
    now: Micros,
}

impl World {
    fn new() -> Self {
        let net = NatNet::new();
        let relay_addr = v4(198, 51, 100, 7, 3478);
        let relay_sock = net.public(relay_addr);
        Self {
            net,
            relay: Relay::new(RelayConfig::default(), [9; 32]),
            relay_sock,
            relay_addr,
            now: 0,
        }
    }

    /// A player's socket behind a router of its own (`None`: no router).
    fn player(&self, n: u8, kind: Option<NatKind>) -> NatSocket {
        match kind {
            Some(k) => {
                let r = self.net.router(Ipv4Addr::new(203, 0, 113, n), k);
                self.net.behind(r, v4(192, 168, n, 20, 5000))
            }
            None => self.net.public(v4(203, 0, 113, n, 5000)),
        }
    }

    fn step(&mut self, links: &mut [&mut dyn Datagram]) {
        self.now += STEP;
        for l in links.iter_mut() {
            l.tick(self.now);
        }
        self.relay.poll(self.now, &mut self.relay_sock, usize::MAX);
    }
}

fn keys(n: u8) -> KeySource {
    KeySource::new([n; 32])
}

/// Opens a room, joins it, and runs until both sides have a session (or 10 s).
fn meet(w: &mut World, a: Option<NatKind>, b: Option<NatKind>) -> (CodeLink<NatSocket>, CodeLink<NatSocket>) {
    let mut host = CodeLink::host(w.player(1, a), w.relay_addr, 4, keys(1));
    while host.state() == LinkState::Opening && w.now < 2_000_000 {
        w.step(&mut [&mut host]);
    }
    assert_eq!(host.state(), LinkState::Ready);
    let code = host.code().unwrap();
    // The code survives being read aloud and typed back.
    let typed = JoinCode::parse(&code.to_string().to_lowercase()).unwrap();
    let mut guest = CodeLink::join(w.player(2, b), w.relay_addr, typed, keys(2));
    let start = w.now;
    while (host.peers().is_empty() || guest.peers().is_empty()) && w.now - start < 10_000_000 {
        w.step(&mut [&mut host, &mut guest]);
    }
    assert_eq!(guest.state(), LinkState::Ready);
    assert_eq!(guest.local(), PeerId(2));
    assert_eq!(host.peers(), vec![PeerId(2)]);
    assert_eq!(guest.peers(), vec![PeerId(1)]);
    (host, guest)
}

/// Runs `secs` of play: each side sends a reliable message every step; returns what arrived.
fn play(
    w: &mut World,
    host: CodeLink<NatSocket>,
    guest: CodeLink<NatSocket>,
    secs: u64,
) -> (
    Endpoint<CodeLink<NatSocket>>,
    Endpoint<CodeLink<NatSocket>>,
    usize,
    usize,
) {
    let mut h = Endpoint::new(host);
    let mut g = Endpoint::new(guest);
    let (mut to_guest, mut to_host) = (0, 0);
    let end = w.now + secs * 1_000_000;
    let mut i: u32 = 0;
    while w.now < end {
        h.send(PeerId(2), Delivery::Reliable, 0, &i.to_le_bytes())
            .unwrap();
        g.send(PeerId(1), Delivery::Reliable, 0, &i.to_le_bytes())
            .unwrap();
        i += 1;
        w.now += STEP;
        h.poll(w.now);
        g.poll(w.now);
        w.relay.poll(w.now, &mut w.relay_sock, usize::MAX);
        while let Some(p) = h.receive() {
            assert_eq!(p.from, PeerId(2));
            to_host += 1;
        }
        while g.receive().is_some() {
            to_guest += 1;
        }
    }
    // Let the last resends land.
    for _ in 0..100 {
        w.now += STEP;
        h.poll(w.now);
        g.poll(w.now);
        w.relay.poll(w.now, &mut w.relay_sock, usize::MAX);
        while h.receive().is_some() {
            to_host += 1;
        }
        while g.receive().is_some() {
            to_guest += 1;
        }
    }
    assert_eq!(
        to_host, i as usize,
        "every reliable message reached the host once"
    );
    assert_eq!(
        to_guest, i as usize,
        "every reliable message reached the guest once"
    );
    (h, g, to_host, to_guest)
}

#[test]
fn cone_routers_connect_directly() {
    let mut w = World::new();
    let (mut host, mut guest) = meet(&mut w, Some(NatKind::Cone), Some(NatKind::Cone));
    // Probes punch both routers within a second or two.
    let start = w.now;
    while (host.path(PeerId(2)) != Some(Path::Direct) || guest.path(PeerId(1)) != Some(Path::Direct))
        && w.now - start < 5_000_000
    {
        w.step(&mut [&mut host, &mut guest]);
    }
    assert_eq!(host.path(PeerId(2)), Some(Path::Direct));
    assert_eq!(guest.path(PeerId(1)), Some(Path::Direct));
    let punched = w.now - start;
    let relayed_before = w.relay.stats().forwarded;
    let (h, g, n, _) = play(&mut w, host, guest, 20);
    // After the switch the relay carries nothing but keep-alives.
    assert_eq!(
        w.relay.stats().forwarded,
        relayed_before,
        "no datagram went through the relay"
    );
    assert_eq!(h.socket().path(PeerId(2)), Some(Path::Direct));
    assert!(g.socket().stats().received_direct as usize >= n);
    eprintln!("direct after {} ms; {n} messages each way", punched / 1000);
}

#[test]
fn symmetric_router_falls_back_to_the_relay() {
    let mut w = World::new();
    let (mut host, mut guest) = meet(&mut w, Some(NatKind::Cone), Some(NatKind::Symmetric));
    for _ in 0..500 {
        w.step(&mut [&mut host, &mut guest]);
    }
    // Ten seconds of probing found no way through: the relay carries it all, and it works.
    assert_eq!(host.path(PeerId(2)), Some(Path::Relay));
    assert_eq!(guest.path(PeerId(1)), Some(Path::Relay));
    let (h, g, n, _) = play(&mut w, host, guest, 20);
    assert!(w.relay.stats().forwarded as usize >= 2 * n);
    assert_eq!(h.socket().path(PeerId(2)), Some(Path::Relay));
    assert_eq!(g.socket().stats().received_direct, 0);
    assert!(w.net.stats().filtered > 0, "the router did turn the probes away");
}

#[test]
fn a_player_without_a_router_and_one_behind_a_cone_go_direct() {
    let mut w = World::new();
    let (mut host, mut guest) = meet(&mut w, None, Some(NatKind::Cone));
    for _ in 0..150 {
        w.step(&mut [&mut host, &mut guest]);
    }
    assert_eq!(host.path(PeerId(2)), Some(Path::Direct));
    assert_eq!(guest.path(PeerId(1)), Some(Path::Direct));
}

#[test]
fn tampered_and_replayed_packets_are_dropped() {
    for kind in [NatKind::Cone, NatKind::Symmetric] {
        let mut w = World::new();
        let (mut host, mut guest) = meet(&mut w, Some(NatKind::Cone), Some(kind));
        for _ in 0..100 {
            w.step(&mut [&mut host, &mut guest]);
        }
        // Flip a byte of the next sealed packet that reaches the guest, on whichever path
        // it takes (direct behind the cone router, through the relay behind the other).
        let refused = guest.stats().refused;
        w.net.tamper_next(guest.socket().local());
        host.send_to(PeerId(2), b"first").unwrap();
        host.send_to(PeerId(2), b"second").unwrap();
        w.step(&mut [&mut host, &mut guest]);
        w.step(&mut [&mut host, &mut guest]);
        assert_eq!(w.net.stats().tampered, 1);
        let mut got = Vec::new();
        while let Some((from, data)) = guest.recv_from() {
            assert_eq!(from, PeerId(1));
            got.push(data);
        }
        assert_eq!(
            got,
            vec![b"second".to_vec()],
            "{kind:?}: the tampered one is gone, the next arrives"
        );
        assert_eq!(guest.stats().refused, refused + 1);
        // A replayed copy of a good packet is refused as well.
        w.net.replay_last(guest.socket().local());
        w.step(&mut [&mut host, &mut guest]);
        assert!(guest.recv_from().is_none(), "{kind:?}: a replay is not delivered");
        assert_eq!(guest.stats().refused, refused + 2);
        assert_eq!(
            guest.path(PeerId(1)),
            Some(if kind == NatKind::Cone {
                Path::Direct
            } else {
                Path::Relay
            })
        );
    }
}

#[test]
fn a_wrong_code_gets_nowhere() {
    let mut w = World::new();
    let mut host = CodeLink::host(w.player(1, Some(NatKind::Cone)), w.relay_addr, 3, keys(1));
    for _ in 0..10 {
        w.step(&mut [&mut host]);
    }
    let code = host.code().unwrap();
    let wrong = JoinCode::new(code.room, code.secret ^ 1);
    let mut guest = CodeLink::join(w.player(2, Some(NatKind::Cone)), w.relay_addr, wrong, keys(2));
    for _ in 0..50 {
        w.step(&mut [&mut host, &mut guest]);
    }
    assert_eq!(guest.state(), LinkState::Failed("net.join.no_room"));
    assert!(host.peers().is_empty());
    // A full room is refused with its own code.
    let mut room = Vec::new();
    for n in 3..6 {
        room.push(CodeLink::join(
            w.player(n, Some(NatKind::Cone)),
            w.relay_addr,
            code,
            keys(n),
        ));
    }
    for _ in 0..50 {
        let mut all: Vec<&mut dyn Datagram> = vec![&mut host];
        all.extend(room.iter_mut().map(|l| l as &mut dyn Datagram));
        w.step(&mut all);
    }
    let states: Vec<LinkState> = room.iter().map(|l| l.state()).collect();
    assert_eq!(
        states,
        vec![
            LinkState::Ready,
            LinkState::Ready,
            LinkState::Failed("net.join.full")
        ]
    );
    // Members meet each other too (a mesh, for rollback play).
    assert_eq!(room[1].peers(), vec![PeerId(1), PeerId(2)]);
    assert_eq!(host.peers(), vec![PeerId(2), PeerId(3)]);
}

#[test]
fn a_guest_notices_the_host_leaving() {
    let mut w = World::new();
    let (mut host, mut guest) = meet(&mut w, Some(NatKind::Cone), Some(NatKind::Cone));
    host.leave();
    for _ in 0..5 {
        w.step(&mut [&mut host, &mut guest]);
    }
    assert_eq!(guest.state(), LinkState::Failed("net.join.closed"));
    assert_eq!(w.relay.stats().rooms, 0);
}

#[test]
fn oversized_and_unknown_sends_are_refused() {
    let mut w = World::new();
    let (mut host, _guest) = meet(&mut w, None, None);
    assert_eq!(
        host.send_to(PeerId(2), &vec![0; MAX_PAYLOAD + 1])
            .unwrap_err()
            .code,
        "net.too_large"
    );
    assert_eq!(
        host.send_to(PeerId(9), b"x").unwrap_err().code,
        "net.unknown_peer"
    );
}

#[test]
fn noise_matches_snow() {
    let psk = [42u8; 32];
    let prologue = b"sproutyard-join/test";
    let params: snow::params::NoiseParams = "Noise_NNpsk0_25519_ChaChaPoly_SHA256".parse().unwrap();
    let mut buf = [0u8; 1024];
    let mut buf2 = [0u8; 1024];

    // Ours starts, snow answers.
    let (init, hello) = Initiator::start(&psk, [5; 32], prologue);
    let mut resp = snow::Builder::new(params.clone())
        .psk(0, &psk)
        .unwrap()
        .prologue(prologue)
        .unwrap()
        .build_responder()
        .unwrap();
    resp.read_message(&hello, &mut buf).unwrap();
    let n = resp.write_message(&[], &mut buf).unwrap();
    let mut ours = init.finish(&buf[..n]).unwrap();
    let mut theirs = resp.into_transport_mode().unwrap();
    // Our sealed datagram is a Noise transport message after its 8-byte counter.
    let mut sealed = Vec::new();
    ours.seal(&[], b"from ours", &mut sealed);
    let m = theirs.read_message(&sealed[8..], &mut buf).unwrap();
    assert_eq!(&buf[..m], b"from ours");
    let n = theirs.write_message(b"from snow", &mut buf).unwrap();
    let mut framed = 0u64.to_le_bytes().to_vec();
    framed.extend_from_slice(&buf[..n]);
    assert_eq!(ours.open(&[], &framed).unwrap(), b"from snow");

    // Snow starts, ours answers.
    let mut init = snow::Builder::new(params)
        .psk(0, &psk)
        .unwrap()
        .prologue(prologue)
        .unwrap()
        .build_initiator()
        .unwrap();
    let n = init.write_message(&[], &mut buf).unwrap();
    let (mut ours, welcome) = Responder::answer(&psk, [6; 32], prologue, &buf[..n]).unwrap();
    init.read_message(&welcome, &mut buf2).unwrap();
    let mut theirs = init.into_transport_mode().unwrap();
    let mut sealed = Vec::new();
    ours.seal(&[], b"answer", &mut sealed);
    let m = theirs.read_message(&sealed[8..], &mut buf).unwrap();
    assert_eq!(&buf[..m], b"answer");
}
