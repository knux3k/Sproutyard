//! How a session reaches the others (decisions 0570, 0817 and 0818): a UDP socket, or a room
//! on a relay joined by code. What is above it is the same either way.
//!
//! Ownership: [`Wire`] is a tagged union that owns its one socket by value, as the
//! [`Endpoint`](crate::Endpoint) above it owns the `Wire`. Nothing here waits or reads a
//! clock: a room is open once [`Wire::ready`] says so, after some calls of [`Datagram::tick`].
//! [`open`] may look a relay's name up, which can take seconds.

use crate::code_link::{CodeLink, KeySource, LinkState, Path};
use crate::meet::{JoinCode, MAX_MEMBERS};
use crate::udp;
use crate::{Conditioned, Datagram, LinkConditions, Micros, NetError, PeerId, UdpDatagram};
use engine_core::{Diagnostic, Errors};
use serde_json::{Value, json};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, ToSocketAddrs, UdpSocket};

/// A session cannot be reached or opened.
pub const CODE: &str = "net.session";

fn err(message: impl Into<String>) -> Errors {
    Diagnostic::error(CODE, message).into()
}

/// UDP with a bad network in front whose clock is the poll's.
pub struct Shaped(Conditioned<UdpDatagram>);

impl Datagram for Shaped {
    fn local(&self) -> PeerId {
        self.0.local()
    }
    fn send_to(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), NetError> {
        self.0.send_to(to, bytes)
    }
    fn recv_from(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.0.recv_from()
    }
    fn tick(&mut self, now: Micros) {
        self.0.set_now(now);
        self.0.tick(now);
    }
}

/// What the endpoint of a peer sends through.
pub enum Wire {
    Udp(Shaped),
    Code(Box<Room>),
}

/// A room on a relay. Its link's clock is the caller's plus `began` ([`Wire::new_clock`]).
pub struct Room {
    link: CodeLink<Shaped>,
    began: Micros,
    now: Micros,
    relay: SocketAddr,
}

impl Datagram for Wire {
    fn local(&self) -> PeerId {
        match self {
            Wire::Udp(s) => s.local(),
            Wire::Code(r) => r.link.local(),
        }
    }
    fn send_to(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), NetError> {
        match self {
            Wire::Udp(s) => s.send_to(to, bytes),
            Wire::Code(r) => r.link.send_to(to, bytes),
        }
    }
    fn recv_from(&mut self) -> Option<(PeerId, Vec<u8>)> {
        match self {
            Wire::Udp(s) => s.recv_from(),
            Wire::Code(r) => r.link.recv_from(),
        }
    }
    fn tick(&mut self, now: Micros) {
        match self {
            Wire::Udp(s) => s.tick(now),
            Wire::Code(r) => {
                r.now = r.began + now;
                r.link.tick(r.now);
            }
        }
    }
}

/// How to open a [`Wire`].
pub struct Open<'a> {
    pub bind: &'a str,
    pub link: LinkConditions,
    pub seed: u64,
    /// `host:port` of a relay; `None` is plain UDP.
    pub relay: Option<&'a str>,
    /// The code of the room to join; `None` opens one.
    pub code: Option<&'a str>,
    /// Never use a direct path.
    pub relay_only: bool,
}

/// Opens the socket, and asks for the room when there is a relay ([`Wire::ready`]). Returns
/// the socket's address too.
pub fn open(o: &Open) -> Result<(Wire, SocketAddr), Errors> {
    let mut addr: SocketAddr = o
        .bind
        .parse()
        .map_err(|e| err(format!("the address to bind, `{}`: {e}", o.bind)))?;
    let relay = o.relay.map(resolve).transpose()?;
    if let Some(relay) = relay
        && (addr.ip().is_unspecified() || addr.ip().is_loopback())
    {
        // The other players of this home network are told this address, so it must be a real
        // one: that of the network card the relay is reached through.
        addr.set_ip(route_to(relay).map_err(|e| err(format!("no way to the relay {relay}: {e}")))?);
    }
    let socket = UdpDatagram::bind(addr).map_err(|e| err(e.to_string()))?;
    let local = socket
        .local_addr()
        .ok_or_else(|| err("the socket has no local address"))?;
    let shaped = Shaped(Conditioned::new(socket, o.link, o.seed));
    let Some(relay) = relay else {
        return Ok((Wire::Udp(shaped), local));
    };
    let keys = KeySource::from_os().map_err(|e| err(e.to_string()))?;
    let at = udp::peer_of(relay);
    let mut link = match o.code {
        Some(text) => {
            let code = JoinCode::parse(text).ok_or_else(|| {
                let d = Diagnostic::error(CODE, format!("`{text}` is not a join code"));
                Errors::from(d.fix("type the 20 letters and digits the host shows"))
            })?;
            CodeLink::join(shaped, at, code, keys)
        }
        // Room for every member a relay allows: a player who comes back has a second place
        // until the relay forgets the first. The session itself says when it is full.
        None => CodeLink::host(shaped, at, MAX_MEMBERS as u8, keys),
    };
    if o.relay_only {
        link = link.relay_only();
    }
    Ok((
        Wire::Code(Box::new(Room {
            link,
            began: 0,
            now: 0,
            relay,
        })),
        local,
    ))
}

/// The IPv4 address of `host:port` (a name is looked up).
fn resolve(text: &str) -> Result<SocketAddr, Errors> {
    text.to_socket_addrs()
        .map_err(|e| err(format!("the relay `{text}`: {e}")))?
        .find(SocketAddr::is_ipv4)
        .ok_or_else(|| err(format!("the relay `{text}` has no IPv4 address")))
}

/// The address of this machine on the way to `relay`. Connecting a UDP socket sends nothing;
/// it asks the system's routing table.
fn route_to(relay: SocketAddr) -> std::io::Result<IpAddr> {
    let s = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))?;
    s.connect(relay)?;
    Ok(s.local_addr()?.ip())
}

/// Why a room could not be opened, joined or kept, in words.
fn refused(why: &str, relay: SocketAddr) -> Errors {
    let text = match why {
        "net.join.no_room" => "no room has this code (a wrong code, or the relay forgot the room)",
        "net.join.full" => "the room is full",
        "net.join.closed" => "the host closed the room",
        "net.join.unreachable" => "the relay does not answer",
        "net.join.version" => "the relay and this program are of different versions",
        _ => "the relay refused",
    };
    err(format!("{text} ({why}, relay {relay})"))
}

impl Wire {
    /// The code of our room: `None` for plain UDP and while a relay opens a new room.
    pub fn code(&self) -> Option<String> {
        match self {
            Wire::Udp(_) => None,
            Wire::Code(r) => r.link.code().map(|c| c.to_string()),
        }
    }

    /// Whether packets can go: at once for plain UDP, for a room when the relay has let us in.
    /// An error once the room is gone for good.
    pub fn ready(&self) -> Result<bool, Errors> {
        let Wire::Code(r) = self else {
            return Ok(true);
        };
        match r.link.state() {
            LinkState::Ready => Ok(true),
            LinkState::Failed(why) => Err(refused(why, r.relay)),
            _ => Ok(false),
        }
    }

    /// The caller's clock starts again at 0 (a program that waited for the room on one clock
    /// and plays on another).
    pub fn new_clock(&mut self) {
        if let Wire::Code(r) = self {
            r.began = r.now;
        }
    }

    /// Tells the relay we leave (a host's leaving closes the room; players with a direct path
    /// to each other keep it). Keep calling [`Datagram::tick`] while [`Wire::held`] is not 0.
    pub fn leave(&mut self) {
        if let Wire::Code(r) = self {
            r.link.leave();
        }
    }

    /// Datagrams a simulated bad network still holds.
    pub fn held(&self) -> usize {
        match self {
            Wire::Udp(s) => s.0.held(),
            Wire::Code(r) => r.link.socket().0.held(),
        }
    }

    /// Datagrams the simulated bad network lost.
    pub fn lost(&self) -> u64 {
        match self {
            Wire::Udp(s) => s.0.lost(),
            Wire::Code(r) => r.link.socket().0.lost(),
        }
    }

    /// For reports and status lines: null for plain UDP.
    pub fn report(&self) -> Value {
        let Wire::Code(r) = self else {
            return Value::Null;
        };
        let count = |p: Path| {
            r.link
                .peers()
                .iter()
                .filter(|&&id| r.link.path(id) == Some(p))
                .count()
        };
        let s = r.link.stats();
        json!({
            "relay": r.relay.to_string(),
            "code": r.link.code().map(|c| c.to_string()),
            "direct": count(Path::Direct),
            "through_relay": count(Path::Relay),
            "sent_direct": s.sent_direct,
            "sent_through_relay": s.sent_relay,
            "refused": s.refused,
        })
    }
}
