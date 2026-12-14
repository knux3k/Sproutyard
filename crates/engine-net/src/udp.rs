//! Plain UDP datagrams (LAN play, dedicated hosts, CI tests on 127.0.0.1). Wrap in
//! [`crate::Endpoint`] for reliable messages. Peer ids are the address packed into 64 bits
//! (IPv4: address << 16 | port), so both sides agree without a handshake.
//!
//! [`Conditioned`] puts a bad network in front of any datagram source (delay, jitter, loss,
//! duplicates on the sending side), so separate processes on one machine can play over real
//! sockets as if far apart (decision 0565).

use crate::loopback::{LinkConditions, Mix};
use crate::transport::{Datagram, Micros, NetError, PeerId, codes};
use std::collections::BTreeMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};

pub struct UdpDatagram {
    socket: UdpSocket,
    local: PeerId,
    /// IPv6 peers get ids from this table (IPv4 ids are the address itself).
    v6: BTreeMap<PeerId, SocketAddr>,
    buf: Vec<u8>,
}

/// The id of an address. IPv6 addresses get a hash-based id kept in a table.
pub fn peer_of(addr: SocketAddr) -> PeerId {
    match addr.ip() {
        IpAddr::V4(ip) => PeerId(((u32::from(ip) as u64) << 16) | addr.port() as u64),
        IpAddr::V6(ip) => {
            // FNV-1a over the address and port; top bit set so it never looks like IPv4.
            let mut h: u64 = 0xcbf2_9ce4_8422_2325;
            for b in ip.octets().iter().chain(addr.port().to_le_bytes().iter()) {
                h = (h ^ *b as u64).wrapping_mul(0x100_0000_01b3);
            }
            PeerId(h | 1 << 63)
        }
    }
}

/// The IPv4 address of an id made by [`peer_of`].
pub fn addr_of(peer: PeerId) -> Option<SocketAddr> {
    if peer.0 >> 48 != 0 {
        return None;
    }
    let ip = Ipv4Addr::from((peer.0 >> 16) as u32);
    Some(SocketAddr::new(IpAddr::V4(ip), (peer.0 & 0xffff) as u16))
}

impl UdpDatagram {
    /// Binds `addr` (port 0 picks a free port) in non-blocking mode.
    pub fn bind(addr: SocketAddr) -> Result<Self, NetError> {
        let io = |e: std::io::Error| NetError::new(codes::IO, format!("udp {addr}: {e}"));
        let socket = UdpSocket::bind(addr).map_err(io)?;
        socket.set_nonblocking(true).map_err(io)?;
        let local = peer_of(socket.local_addr().map_err(io)?);
        Ok(Self {
            socket,
            local,
            v6: BTreeMap::new(),
            buf: vec![0; 65536],
        })
    }

    pub fn local_addr(&self) -> Option<SocketAddr> {
        self.socket.local_addr().ok()
    }

    /// Makes an IPv6 peer reachable by id (IPv4 peers need nothing).
    pub fn add_peer(&mut self, addr: SocketAddr) -> PeerId {
        let id = peer_of(addr);
        if addr.is_ipv6() {
            self.v6.insert(id, addr);
        }
        id
    }
}

impl Datagram for UdpDatagram {
    fn local(&self) -> PeerId {
        self.local
    }

    fn send_to(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), NetError> {
        let addr = addr_of(to)
            .or_else(|| self.v6.get(&to).copied())
            .ok_or_else(|| NetError::new(codes::UNKNOWN_PEER, format!("no address for {to}")))?;
        match self.socket.send_to(bytes, addr) {
            Ok(_) => Ok(()),
            // A full send buffer is a lost datagram, not an error.
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Ok(()),
            Err(e) => Err(NetError::new(codes::IO, format!("udp send to {addr}: {e}"))),
        }
    }

    fn recv_from(&mut self) -> Option<(PeerId, Vec<u8>)> {
        for _ in 0..64 {
            match self.socket.recv_from(&mut self.buf) {
                Ok((n, addr)) => {
                    let id = peer_of(addr);
                    if addr.is_ipv6() {
                        self.v6.insert(id, addr);
                    }
                    return Some((id, self.buf[..n].to_vec()));
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return None,
                // Windows reports an earlier send's ICMP "port unreachable" here; skip it.
                Err(_) => continue,
            }
        }
        None
    }
}

/// Datagrams held back by [`Conditioned`] at most; more are lost (a full router queue), so
/// a stalled caller cannot grow memory without limit.
pub const MAX_HELD: usize = 4096;

/// A datagram source whose sends go through [`LinkConditions`]: each datagram is lost,
/// sent once or sent twice, and leaves after the latency plus a random part of the jitter.
/// The caller passes the time with [`Conditioned::set_now`] before each poll (nothing in this
/// crate reads the clock); held datagrams leave on the first send or receive at or after
/// their time. Receiving is untouched: each side shapes what it sends, so a link between two
/// conditioned sockets gets the delay once per direction.
pub struct Conditioned<D: Datagram> {
    inner: D,
    link: LinkConditions,
    rng: Mix,
    now: Micros,
    /// Ordered by leave time, then send order. The bytes are owned here until they leave.
    held: BTreeMap<(Micros, u64), (PeerId, Vec<u8>)>,
    order: u64,
    lost: u64,
}

impl<D: Datagram> Conditioned<D> {
    /// Wraps `inner`; `seed` makes the losses and delays repeatable for the same calls.
    pub fn new(inner: D, link: LinkConditions, seed: u64) -> Self {
        Self {
            inner,
            link,
            rng: Mix(seed),
            now: 0,
            held: BTreeMap::new(),
            order: 0,
            lost: 0,
        }
    }

    /// The current time in microseconds; sends that are due leave now.
    pub fn set_now(&mut self, now: Micros) {
        self.now = self.now.max(now);
        self.release();
    }

    pub fn inner(&self) -> &D {
        &self.inner
    }

    /// Datagrams dropped on purpose (the loss chance, or a full hold queue).
    pub fn lost(&self) -> u64 {
        self.lost
    }

    /// Datagrams waiting for their time.
    pub fn held(&self) -> usize {
        self.held.len()
    }

    fn release(&mut self) {
        while let Some(entry) = self.held.first_entry() {
            if entry.key().0 > self.now {
                break;
            }
            let (to, bytes) = entry.remove();
            // A send that fails at its later time is a lost datagram, like on a real link.
            if self.inner.send_to(to, &bytes).is_err() {
                self.lost += 1;
            }
        }
    }
}

impl<D: Datagram> Datagram for Conditioned<D> {
    fn local(&self) -> PeerId {
        self.inner.local()
    }

    fn send_to(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), NetError> {
        let c = self.link;
        let copies = if self.rng.unit() < c.loss {
            0
        } else if self.rng.unit() < c.duplicate {
            2
        } else {
            1
        };
        if copies == 0 {
            self.lost += 1;
        }
        for _ in 0..copies {
            if self.held.len() >= MAX_HELD {
                self.lost += 1;
                continue;
            }
            let jitter = c.jitter_ms * self.rng.unit();
            let delay = ((c.latency_ms + jitter) * 1000.0).max(0.0) as Micros;
            self.held
                .insert((self.now + delay, self.order), (to, bytes.to_vec()));
            self.order += 1;
        }
        self.release();
        Ok(())
    }

    fn recv_from(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.release();
        self.inner.recv_from()
    }

    /// Passes time to the wrapped source only; this wrapper's own clock stays with
    /// [`Conditioned::set_now`], as before.
    fn tick(&mut self, now: Micros) {
        self.inner.tick(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LoopbackNet, Micros};

    #[test]
    fn conditioned_delays_loses_and_duplicates() {
        // A clean loopback below, so every effect comes from the wrapper.
        let net = LoopbackNet::new(1, LinkConditions::default());
        let link = LinkConditions {
            latency_ms: 150.0,
            jitter_ms: 20.0,
            loss: 0.05,
            duplicate: 0.05,
        };
        let mut a = Conditioned::new(net.endpoint(), link, 9);
        let mut b = net.endpoint();
        for i in 0..1000u16 {
            a.send_to(b.local(), &i.to_le_bytes()).unwrap();
        }
        let mut t: Micros = 0;
        let mut got = Vec::new();
        while t <= 200_000 {
            a.set_now(t);
            net.advance(1000);
            while let Some((_, d)) = b.recv_from() {
                got.push((t, u16::from_le_bytes([d[0], d[1]])));
            }
            t += 1000;
        }
        assert!(
            got.iter().all(|(at, _)| *at >= 149_000),
            "nothing before the delay"
        );
        assert_eq!(a.held(), 0, "all left within delay + jitter");
        let n = got.len();
        assert!((900..=1100).contains(&n), "about 5% lost and 5% twice: {n}");
        assert!(a.lost() > 20 && a.lost() < 90, "{}", a.lost());
        assert!(got.windows(2).any(|w| w[0].1 > w[1].1), "jitter reorders");
    }

    #[test]
    fn conditioned_hold_queue_is_bounded() {
        let net = LoopbackNet::new(1, LinkConditions::default());
        let link = LinkConditions {
            latency_ms: 1000.0,
            ..LinkConditions::default()
        };
        let mut a = Conditioned::new(net.endpoint(), link, 1);
        let b = net.endpoint();
        for _ in 0..MAX_HELD + 10 {
            a.send_to(b.local(), &[0]).unwrap();
        }
        assert_eq!(a.held(), MAX_HELD);
        assert_eq!(a.lost(), 10);
    }

    #[test]
    fn ids_round_trip() {
        let a: SocketAddr = "192.168.1.20:27015".parse().unwrap();
        assert_eq!(addr_of(peer_of(a)), Some(a));
        let b: SocketAddr = "[::1]:9000".parse().unwrap();
        assert_eq!(addr_of(peer_of(b)), None);
    }
}
