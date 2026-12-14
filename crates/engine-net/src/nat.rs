//! A simulated internet with home routers that translate addresses (NAT), for proving
//! by-code connections in one process (decision 0570). Like [`crate::LoopbackNet`] it is
//! one shared hub behind a mutex; sockets are cheap handles.
//!
//! Every router keeps a mapping from a player's own address to a port on its public address
//! and lets a reply in only from an address the player has sent to (address-and-port
//! dependent filtering, what most home routers do). [`NatKind::Cone`] keeps one public port
//! per player address, so a peer can reach it at the address the relay saw: a direct path can
//! be punched. [`NatKind::Symmetric`] takes a new public port for every destination, so the
//! address the relay saw is useless to a peer: only the relay path works.
//!
//! Delivery is instant and lossless; conditions belong to [`crate::LinkConditions`] tests.

use crate::meet::kind;
use crate::transport::{Datagram, NetError, PeerId, codes};
use crate::udp::{addr_of, peer_of};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};

/// How a router maps outgoing traffic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NatKind {
    /// One public port per player address (endpoint-independent mapping).
    Cone,
    /// A new public port per destination (endpoint-dependent mapping).
    Symmetric,
}

/// Counters of the simulated network.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NatStats {
    pub delivered: u64,
    /// Dropped by a router's filter (no earlier packet out to that address).
    pub filtered: u64,
    /// Sent to an address nobody has.
    pub unroutable: u64,
    pub tampered: u64,
}

struct Router {
    ip: Ipv4Addr,
    kind: NatKind,
    next_port: u16,
    /// Inside address -> socket index.
    lan: BTreeMap<PeerId, usize>,
    /// (inside address, destination or 0 for cone) -> public port.
    map: BTreeMap<(PeerId, PeerId), u16>,
    /// Public port -> socket index.
    back: BTreeMap<u16, usize>,
    /// (public port, remote) pairs a reply may come from.
    open: BTreeSet<(u16, PeerId)>,
}

struct Sock {
    addr: PeerId,
    router: Option<usize>,
    inbox: VecDeque<(PeerId, Vec<u8>)>,
    /// The last sealed packet that arrived, for [`NatNet::replay_last`].
    last_sealed: Option<(PeerId, Vec<u8>)>,
}

struct Hub {
    sockets: Vec<Sock>,
    /// Public address -> socket index.
    public: BTreeMap<PeerId, usize>,
    routers: Vec<Router>,
    /// Flip a byte of the next sealed peer packet that arrives at this socket address.
    tamper: BTreeSet<PeerId>,
    stats: NatStats,
}

/// The shared simulated internet. Clone it freely.
#[derive(Clone)]
pub struct NatNet(Arc<Mutex<Hub>>);

/// A router on a [`NatNet`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RouterId(usize);

/// An address from four bytes and a port.
pub fn v4(a: u8, b: u8, c: u8, d: u8, port: u16) -> PeerId {
    peer_of(SocketAddr::new(IpAddr::V4(Ipv4Addr::new(a, b, c, d)), port))
}

impl Default for NatNet {
    fn default() -> Self {
        Self::new()
    }
}

impl NatNet {
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(Hub {
            sockets: Vec::new(),
            public: BTreeMap::new(),
            routers: Vec::new(),
            tamper: BTreeSet::new(),
            stats: NatStats::default(),
        })))
    }

    fn hub(&self) -> MutexGuard<'_, Hub> {
        // A panic in another test thread must not poison every later call.
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn add(&self, addr: PeerId, router: Option<usize>) -> NatSocket {
        let mut h = self.hub();
        let id = h.sockets.len();
        h.sockets.push(Sock {
            addr,
            router,
            inbox: VecDeque::new(),
            last_sealed: None,
        });
        match router {
            Some(r) => {
                if let Some(r) = h.routers.get_mut(r) {
                    r.lan.insert(addr, id);
                }
            }
            None => {
                h.public.insert(addr, id);
            }
        }
        NatSocket {
            net: self.clone(),
            id,
            addr,
        }
    }

    /// A socket with a public address (a relay, a player without a router).
    pub fn public(&self, addr: PeerId) -> NatSocket {
        self.add(addr, None)
    }

    /// A home router with the public IPv4 address `ip`.
    pub fn router(&self, ip: Ipv4Addr, kind: NatKind) -> RouterId {
        let mut h = self.hub();
        h.routers.push(Router {
            ip,
            kind,
            next_port: 40000,
            lan: BTreeMap::new(),
            map: BTreeMap::new(),
            back: BTreeMap::new(),
            open: BTreeSet::new(),
        });
        RouterId(h.routers.len() - 1)
    }

    /// A socket inside `router`'s network at `inside` (for example 192.168.1.10:5000).
    pub fn behind(&self, router: RouterId, inside: PeerId) -> NatSocket {
        self.add(inside, Some(router.0))
    }

    /// Flips one byte of the next sealed peer packet (straight, or forwarded by a relay) that
    /// arrives at the socket whose own address is `at`.
    pub fn tamper_next(&self, at: PeerId) {
        self.hub().tamper.insert(at);
    }

    /// Delivers the last sealed packet that arrived at `at` once more, as an attacker on the
    /// path would replay it.
    pub fn replay_last(&self, at: PeerId) {
        let mut h = self.hub();
        let Some(i) = h.sockets.iter().position(|s| s.addr == at) else {
            return;
        };
        if let Some(s) = h.sockets.get_mut(i)
            && let Some(p) = s.last_sealed.clone()
        // The copy stays for another replay.
        {
            s.inbox.push_back(p);
        }
    }

    pub fn stats(&self) -> NatStats {
        self.hub().stats
    }
}

impl Hub {
    fn send(&mut self, from: usize, to: PeerId, bytes: &[u8]) {
        let Some(sock) = self.sockets.get(from) else {
            return;
        };
        let (from_addr, router) = (sock.addr, sock.router);
        let data = bytes.to_vec();
        // Out through the sender's router, if it has one.
        let mut src = from_addr;
        if let Some(r) = router.and_then(|r| self.routers.get_mut(r)) {
            // The same home network: straight across, no translation.
            if let Some(&peer) = r.lan.get(&to) {
                self.deliver(peer, from_addr, data);
                return;
            }
            let key = (
                from_addr,
                if r.kind == NatKind::Symmetric {
                    to
                } else {
                    PeerId(0)
                },
            );
            let port = match r.map.get(&key) {
                Some(&p) => p,
                None => {
                    let p = r.next_port;
                    r.next_port = r.next_port.wrapping_add(1).max(1024);
                    r.map.insert(key, p);
                    r.back.insert(p, from);
                    p
                }
            };
            r.open.insert((port, to));
            src = peer_of(SocketAddr::new(IpAddr::V4(r.ip), port));
        }
        // In through the receiver's router, if `to` is a router's public address.
        let Some(dest) = addr_of(to) else {
            self.stats.unroutable += 1;
            return;
        };
        let target = match self.routers.iter().find(|r| IpAddr::V4(r.ip) == dest.ip()) {
            Some(r) if !r.open.contains(&(dest.port(), src)) => {
                self.stats.filtered += 1;
                return;
            }
            Some(r) => r.back.get(&dest.port()).copied(),
            None => self.public.get(&to).copied(),
        };
        match target {
            Some(t) => self.deliver(t, src, data),
            None => self.stats.unroutable += 1,
        }
    }

    fn deliver(&mut self, to: usize, from: PeerId, mut data: Vec<u8>) {
        // A sealed peer packet, sent straight or wrapped by the relay: its last byte is in
        // the tag either way.
        let sealed = matches!(data.first(), Some(&kind::SEALED) | Some(&kind::DATA))
            && data.len() > 2 * crate::meet::PeerHeader::LEN;
        if let Some(s) = self.sockets.get(to)
            && sealed
            && self.tamper.remove(&s.addr)
        {
            let last = data.len() - 1;
            data[last] ^= 0x40;
            self.stats.tampered += 1;
        }
        if let Some(s) = self.sockets.get_mut(to) {
            if sealed {
                s.last_sealed = Some((from, data.clone())); // One packet kept per socket for replay tests.
            }
            s.inbox.push_back((from, data));
            self.stats.delivered += 1;
        }
    }
}

/// One socket on a [`NatNet`].
pub struct NatSocket {
    net: NatNet,
    id: usize,
    addr: PeerId,
}

impl Datagram for NatSocket {
    /// The socket's own address (inside its router's network when behind one).
    fn local(&self) -> PeerId {
        self.addr
    }

    fn send_to(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), NetError> {
        if bytes.len() > 65_507 {
            return Err(NetError::new(codes::TOO_LARGE, "datagram over 65,507 bytes"));
        }
        self.net.hub().send(self.id, to, bytes);
        Ok(())
    }

    fn recv_from(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.net.hub().sockets.get_mut(self.id)?.inbox.pop_front()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen_by_relay(relay: &mut NatSocket, s: &mut NatSocket) -> PeerId {
        s.send_to(relay.local(), b"hi").unwrap();
        relay.recv_from().unwrap().0
    }

    #[test]
    fn cone_routers_punch_through() {
        let net = NatNet::new();
        let mut relay = net.public(v4(198, 51, 100, 1, 3478));
        let ra = net.router(Ipv4Addr::new(203, 0, 113, 1), NatKind::Cone);
        let rb = net.router(Ipv4Addr::new(203, 0, 113, 2), NatKind::Cone);
        let mut a = net.behind(ra, v4(192, 168, 1, 2, 5000));
        let mut b = net.behind(rb, v4(192, 168, 1, 2, 5000));
        let a_pub = seen_by_relay(&mut relay, &mut a);
        let b_pub = seen_by_relay(&mut relay, &mut b);
        // a's first packet is filtered at b's router; it opens a's side for b.
        a.send_to(b_pub, b"1").unwrap();
        assert!(b.recv_from().is_none());
        assert_eq!(net.stats().filtered, 1);
        b.send_to(a_pub, b"2").unwrap();
        assert_eq!(a.recv_from(), Some((b_pub, b"2".to_vec())));
        a.send_to(b_pub, b"3").unwrap();
        assert_eq!(b.recv_from(), Some((a_pub, b"3".to_vec())));
    }

    #[test]
    fn symmetric_router_defeats_punching() {
        let net = NatNet::new();
        let mut relay = net.public(v4(198, 51, 100, 1, 3478));
        let ra = net.router(Ipv4Addr::new(203, 0, 113, 1), NatKind::Cone);
        let rb = net.router(Ipv4Addr::new(203, 0, 113, 2), NatKind::Symmetric);
        let mut a = net.behind(ra, v4(192, 168, 1, 2, 5000));
        let mut b = net.behind(rb, v4(192, 168, 1, 3, 5000));
        let a_pub = seen_by_relay(&mut relay, &mut a);
        let b_pub = seen_by_relay(&mut relay, &mut b);
        for _ in 0..3 {
            a.send_to(b_pub, b"x").unwrap();
            b.send_to(a_pub, b"y").unwrap();
        }
        // b's packets leave from a port a never sent to; a's go to the relay's port.
        assert!(a.recv_from().is_none());
        assert!(b.recv_from().is_none());
        // The relay still reaches both.
        relay.send_to(b_pub, b"r").unwrap();
        assert!(b.recv_from().is_some());
    }

    #[test]
    fn same_home_network_goes_straight_across() {
        let net = NatNet::new();
        let r = net.router(Ipv4Addr::new(203, 0, 113, 1), NatKind::Symmetric);
        let mut a = net.behind(r, v4(192, 168, 1, 2, 5000));
        let b = v4(192, 168, 1, 3, 5000);
        let mut bs = net.behind(r, b);
        a.send_to(b, b"lan").unwrap();
        assert_eq!(bs.recv_from(), Some((a.local(), b"lan".to_vec())));
    }
}
