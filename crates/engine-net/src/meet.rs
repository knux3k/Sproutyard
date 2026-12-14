//! Meeting by join code (decision 0570): the wire format between players and a relay, the
//! peer-to-peer packet header, and the join code itself. No crypto and no sockets here, so
//! the relay program and fuzzers use it without the `join-code` feature.
//!
//! Every message starts with a kind byte and [`VERSION`]. Decoders never panic, refuse
//! anything over [`MAX_DATAGRAM`] and return `None` for any malformed input (TLS-8 rule).
//!
//! Player to relay: `Open` (become member 0 of a new room), `Join` (by room and tag), `Keep`
//! (every few seconds; also keeps the home router's mapping), `Send` (forward to a member),
//! `Leave`. Relay to player: `Opened`, `Joined` (with every member's addresses), `Peer` (a
//! new member), `Data` (forwarded), `Gone`, `Refused`.
//!
//! What the relay forwards is opaque to it: [`PeerHeader`] packets whose bodies are sealed
//! end to end. The relay sees room numbers, tags, addresses and sizes, never contents.

use crate::transport::PeerId;
use crate::wire::{Reader, Writer};
use std::fmt;

/// Protocol version; both relay and players check it and refuse others with a message.
pub const VERSION: u8 = 1;
/// Largest room: a host and 15 others.
pub const MAX_MEMBERS: usize = 16;
/// Largest datagram on either path. A peer's application datagram is at most
/// [`MAX_PAYLOAD`]; headers and the tag fit in the rest.
pub const MAX_DATAGRAM: usize = 1400;
/// Largest application datagram a by-code link carries (the reliability layer's datagrams
/// are smaller: [`crate::MAX_UNRELIABLE`] plus a few header bytes).
pub const MAX_PAYLOAD: usize = 1200;
/// Bits of the room number in a join code; the rest of the code is the secret.
pub const ROOM_BITS: u32 = 25;
/// Bits of the secret in a join code.
pub const SECRET_BITS: u32 = 75;

pub mod kind {
    pub const OPEN: u8 = 0x01;
    pub const JOIN: u8 = 0x02;
    pub const KEEP: u8 = 0x03;
    pub const SEND: u8 = 0x04;
    pub const LEAVE: u8 = 0x05;
    pub const OPENED: u8 = 0x81;
    pub const JOINED: u8 = 0x82;
    pub const PEER: u8 = 0x83;
    pub const DATA: u8 = 0x84;
    pub const GONE: u8 = 0x85;
    pub const REFUSED: u8 = 0x8f;
    /// Peer to peer: the first handshake message.
    pub const HELLO: u8 = 0x20;
    /// Peer to peer: the second handshake message.
    pub const WELCOME: u8 = 0x21;
    /// Peer to peer: a sealed datagram.
    pub const SEALED: u8 = 0x22;
}

/// Why a relay refused. Stable numbers on the wire and stable codes in errors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The two sides speak different protocol versions.
    Version,
    /// No room with that number and tag (or it closed). The two are not told apart.
    NoRoom,
    /// The room has all its members.
    Full,
    /// The relay holds as many rooms as it may, or is turning away new players for a moment.
    Busy,
}

impl Refusal {
    pub fn to_byte(self) -> u8 {
        match self {
            Refusal::Version => 1,
            Refusal::NoRoom => 2,
            Refusal::Full => 3,
            Refusal::Busy => 4,
        }
    }
    pub fn from_byte(b: u8) -> Option<Self> {
        Some(match b {
            1 => Refusal::Version,
            2 => Refusal::NoRoom,
            3 => Refusal::Full,
            4 => Refusal::Busy,
            _ => return None,
        })
    }
    /// The stable error code (`net.join.*`).
    pub fn code(self) -> &'static str {
        match self {
            Refusal::Version => "net.join.version",
            Refusal::NoRoom => "net.join.no_room",
            Refusal::Full => "net.join.full",
            Refusal::Busy => "net.join.busy",
        }
    }
}

/// A member's two addresses: as the relay saw it, and as the member sees itself (the same
/// home network can use the second).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MemberAddr {
    pub member: u8,
    pub public: PeerId,
    pub local: PeerId,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToRelay<'a> {
    Open {
        tag: u64,
        local: PeerId,
        max_members: u8,
    },
    Join {
        room: u32,
        tag: u64,
        local: PeerId,
    },
    Keep {
        room: u32,
        token: u64,
    },
    Send {
        room: u32,
        token: u64,
        to: u8,
        payload: &'a [u8],
    },
    Leave {
        room: u32,
        token: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FromRelay<'a> {
    Opened {
        room: u32,
        token: u64,
        public: PeerId,
    },
    Joined {
        room: u32,
        token: u64,
        member: u8,
        public: PeerId,
        members: Vec<MemberAddr>,
    },
    Peer(MemberAddr),
    Data {
        from: u8,
        payload: &'a [u8],
    },
    Gone {
        member: u8,
    },
    /// `version` is the relay's own, so a player can say which side is old.
    Refused {
        reason: Refusal,
        version: u8,
    },
}

fn head(kind: u8, out: &mut Vec<u8>) -> Writer {
    out.clear();
    let mut w = Writer {
        buf: std::mem::take(out),
    };
    w.u8(kind).u8(VERSION);
    w
}

impl ToRelay<'_> {
    /// Writes the message into `out` (cleared first; its allocation is reused).
    pub fn encode(&self, out: &mut Vec<u8>) {
        let mut w = match *self {
            ToRelay::Open {
                tag,
                local,
                max_members,
            } => {
                let mut w = head(kind::OPEN, out);
                w.u64(tag).u64(local.0).u8(max_members);
                w
            }
            ToRelay::Join { room, tag, local } => {
                let mut w = head(kind::JOIN, out);
                w.u32(room).u64(tag).u64(local.0);
                w
            }
            ToRelay::Keep { room, token } => {
                let mut w = head(kind::KEEP, out);
                w.u32(room).u64(token);
                w
            }
            ToRelay::Send {
                room,
                token,
                to,
                payload,
            } => {
                let mut w = head(kind::SEND, out);
                w.u32(room).u64(token).u8(to).raw(payload);
                w
            }
            ToRelay::Leave { room, token } => {
                let mut w = head(kind::LEAVE, out);
                w.u32(room).u64(token);
                w
            }
        };
        *out = std::mem::take(&mut w.buf);
    }

    /// Reads a message. `Err(version)` when the kind is known but the version is not ours,
    /// so the relay can refuse with [`Refusal::Version`]; `Ok(None)` for anything malformed.
    pub fn decode(bytes: &[u8]) -> Result<Option<ToRelay<'_>>, u8> {
        if bytes.len() > MAX_DATAGRAM || bytes.len() < 2 {
            return Ok(None);
        }
        if !(kind::OPEN..=kind::LEAVE).contains(&bytes[0]) {
            return Ok(None);
        }
        if bytes[1] != VERSION {
            return Err(bytes[1]);
        }
        let mut r = Reader::new(&bytes[2..]);
        let msg = (|| {
            Some(match bytes[0] {
                kind::OPEN => ToRelay::Open {
                    tag: r.u64()?,
                    local: PeerId(r.u64()?),
                    max_members: r.u8()?,
                },
                kind::JOIN => ToRelay::Join {
                    room: r.u32()?,
                    tag: r.u64()?,
                    local: PeerId(r.u64()?),
                },
                kind::KEEP => ToRelay::Keep {
                    room: r.u32()?,
                    token: r.u64()?,
                },
                kind::SEND => ToRelay::Send {
                    room: r.u32()?,
                    token: r.u64()?,
                    to: r.u8()?,
                    payload: r.rest(),
                },
                kind::LEAVE => ToRelay::Leave {
                    room: r.u32()?,
                    token: r.u64()?,
                },
                _ => return None,
            })
        })();
        Ok(msg.filter(|_| r.is_done()))
    }
}

impl FromRelay<'_> {
    pub fn encode(&self, out: &mut Vec<u8>) {
        let mut w = match self {
            FromRelay::Opened { room, token, public } => {
                let mut w = head(kind::OPENED, out);
                w.u32(*room).u64(*token).u64(public.0);
                w
            }
            FromRelay::Joined {
                room,
                token,
                member,
                public,
                members,
            } => {
                let mut w = head(kind::JOINED, out);
                w.u32(*room).u64(*token).u8(*member).u64(public.0);
                let n = members.len().min(MAX_MEMBERS);
                w.u8(n as u8);
                for m in &members[..n] {
                    w.u8(m.member).u64(m.public.0).u64(m.local.0);
                }
                w
            }
            FromRelay::Peer(m) => {
                let mut w = head(kind::PEER, out);
                w.u8(m.member).u64(m.public.0).u64(m.local.0);
                w
            }
            FromRelay::Data { from, payload } => {
                let mut w = head(kind::DATA, out);
                w.u8(*from).raw(payload);
                w
            }
            FromRelay::Gone { member } => {
                let mut w = head(kind::GONE, out);
                w.u8(*member);
                w
            }
            FromRelay::Refused { reason, .. } => {
                let mut w = head(kind::REFUSED, out);
                w.u8(reason.to_byte());
                w
            }
        };
        *out = std::mem::take(&mut w.buf);
    }

    /// Reads a relay message. A refusal is read whatever its version (so an old player still
    /// learns why); anything else of another version is `None`.
    pub fn decode(bytes: &[u8]) -> Option<FromRelay<'_>> {
        if bytes.len() > MAX_DATAGRAM || bytes.len() < 2 {
            return None;
        }
        let version = bytes[1];
        let mut r = Reader::new(&bytes[2..]);
        let addr = |r: &mut Reader| -> Option<MemberAddr> {
            Some(MemberAddr {
                member: r.u8()?,
                public: PeerId(r.u64()?),
                local: PeerId(r.u64()?),
            })
        };
        if bytes[0] == kind::REFUSED {
            let reason = Refusal::from_byte(r.u8()?)?;
            return Some(FromRelay::Refused { reason, version });
        }
        if version != VERSION {
            return None;
        }
        let msg = match bytes[0] {
            kind::OPENED => FromRelay::Opened {
                room: r.u32()?,
                token: r.u64()?,
                public: PeerId(r.u64()?),
            },
            kind::JOINED => {
                let room = r.u32()?;
                let token = r.u64()?;
                let member = r.u8()?;
                let public = PeerId(r.u64()?);
                let n = r.u8()? as usize;
                if n > MAX_MEMBERS {
                    return None;
                }
                let mut members = Vec::with_capacity(n);
                for _ in 0..n {
                    members.push(addr(&mut r)?);
                }
                FromRelay::Joined {
                    room,
                    token,
                    member,
                    public,
                    members,
                }
            }
            kind::PEER => FromRelay::Peer(addr(&mut r)?),
            kind::DATA => FromRelay::Data {
                from: r.u8()?,
                payload: r.rest(),
            },
            kind::GONE => FromRelay::Gone { member: r.u8()? },
            _ => return None,
        };
        r.is_done().then_some(msg)
    }
}

/// The clear header of a peer-to-peer packet (handshake or sealed). For a sealed packet the
/// whole header is the AEAD's associated data, so changing any byte of it fails the tag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PeerHeader {
    pub kind: u8,
    pub room: u32,
    pub from: u8,
    pub to: u8,
}

impl PeerHeader {
    pub const LEN: usize = 8;

    pub fn write(&self, out: &mut Vec<u8>) {
        out.push(self.kind);
        out.push(VERSION);
        out.extend_from_slice(&self.room.to_le_bytes());
        out.push(self.from);
        out.push(self.to);
    }

    /// The header and the body after it; `None` when short, oversized, of another version or
    /// not a peer kind.
    pub fn read(bytes: &[u8]) -> Option<(PeerHeader, &[u8])> {
        if bytes.len() > MAX_DATAGRAM || bytes.len() < Self::LEN || bytes[1] != VERSION {
            return None;
        }
        if !(kind::HELLO..=kind::SEALED).contains(&bytes[0]) {
            return None;
        }
        let room = u32::from_le_bytes([bytes[2], bytes[3], bytes[4], bytes[5]]);
        let h = PeerHeader {
            kind: bytes[0],
            room,
            from: bytes[6],
            to: bytes[7],
        };
        Some((h, &bytes[Self::LEN..]))
    }
}

/// A join code: the room number and a secret, shown as 20 letters and digits in four groups
/// (`7KQ2M-X9TPA-...`). Crockford base32: no I, L, O or U; reading accepts lower case, I and L
/// as 1, O as 0, and ignores dashes and spaces. The room number goes to the relay; the secret
/// never leaves the players' machines (decision 0571).
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct JoinCode {
    pub room: u32,
    /// The low [`SECRET_BITS`] bits are used.
    pub secret: u128,
}

const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

impl JoinCode {
    /// Builds a code; the room and secret are cut to their bit counts.
    pub fn new(room: u32, secret: u128) -> Self {
        Self {
            room: room & ((1 << ROOM_BITS) - 1),
            secret: secret & ((1u128 << SECRET_BITS) - 1),
        }
    }

    fn bits(&self) -> u128 {
        (u128::from(self.room) << SECRET_BITS) | self.secret
    }

    /// Reads a code typed by a person. `None` when it is not 20 valid characters.
    pub fn parse(text: &str) -> Option<Self> {
        let mut bits: u128 = 0;
        let mut n = 0;
        for c in text.chars() {
            let v = match c.to_ascii_uppercase() {
                '-' | ' ' => continue,
                'I' | 'L' => 1,
                'O' => 0,
                c => ALPHABET.iter().position(|&a| a as char == c)? as u128,
            };
            n += 1;
            if n > 20 {
                return None;
            }
            bits = (bits << 5) | v;
        }
        if n != 20 {
            return None;
        }
        Some(Self::new((bits >> SECRET_BITS) as u32, bits))
    }
}

impl fmt::Display for JoinCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let bits = self.bits();
        for i in 0..20 {
            if i > 0 && i % 5 == 0 {
                f.write_str("-")?;
            }
            let v = (bits >> (5 * (19 - i))) & 31;
            write!(f, "{}", ALPHABET[v as usize] as char)?;
        }
        Ok(())
    }
}

/// Never print the secret by accident: debug output shows the room only.
impl fmt::Debug for JoinCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "JoinCode {{ room: {}, secret: .. }}", self.room)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn code_round_trip_and_typing_slips() {
        let c = JoinCode::new(0x1AB_CDEF, 0x7FF0_1234_5678_9ABC_DEF0);
        let text = c.to_string();
        assert_eq!(text.len(), 23);
        assert_eq!(JoinCode::parse(&text), Some(c));
        let typed = text
            .to_lowercase()
            .replace('-', " ")
            .replace('1', "l")
            .replace('0', "o");
        assert_eq!(JoinCode::parse(&typed), Some(c));
        assert_eq!(JoinCode::parse(&text[..20]), None);
        assert_eq!(JoinCode::parse(&format!("{text}A")), None);
        assert_eq!(JoinCode::parse("UUUUU-UUUUU-UUUUU-UUUUU"), None);
        assert!(!format!("{c:?}").contains(&text[6..10]));
    }

    #[test]
    fn relay_messages_round_trip() {
        let mut out = Vec::new();
        let msgs = [
            ToRelay::Open {
                tag: 9,
                local: PeerId(5),
                max_members: 4,
            },
            ToRelay::Join {
                room: 3,
                tag: 9,
                local: PeerId(6),
            },
            ToRelay::Keep { room: 3, token: 77 },
            ToRelay::Send {
                room: 3,
                token: 77,
                to: 1,
                payload: b"abc",
            },
            ToRelay::Leave { room: 3, token: 77 },
        ];
        for m in &msgs {
            m.encode(&mut out);
            assert_eq!(ToRelay::decode(&out), Ok(Some(m.clone())));
            assert_eq!(
                ToRelay::decode(&out[..out.len() - 1]).ok().flatten().is_some(),
                matches!(m, ToRelay::Send { .. })
            );
        }
        let a = MemberAddr {
            member: 0,
            public: PeerId(1),
            local: PeerId(2),
        };
        let back = [
            FromRelay::Opened {
                room: 3,
                token: 1,
                public: PeerId(8),
            },
            FromRelay::Joined {
                room: 3,
                token: 1,
                member: 1,
                public: PeerId(8),
                members: vec![a],
            },
            FromRelay::Peer(a),
            FromRelay::Data {
                from: 2,
                payload: b"xyz",
            },
            FromRelay::Gone { member: 2 },
            FromRelay::Refused {
                reason: Refusal::Full,
                version: VERSION,
            },
        ];
        for m in &back {
            m.encode(&mut out);
            assert_eq!(FromRelay::decode(&out).as_ref(), Some(m));
        }
        // Another version: refused with the number, except a refusal, which is still read.
        ToRelay::Keep { room: 1, token: 2 }.encode(&mut out);
        out[1] = 9;
        assert_eq!(ToRelay::decode(&out), Err(9));
        FromRelay::Refused {
            reason: Refusal::Version,
            version: 1,
        }
        .encode(&mut out);
        out[1] = 2;
        assert_eq!(
            FromRelay::decode(&out),
            Some(FromRelay::Refused {
                reason: Refusal::Version,
                version: 2
            })
        );
    }

    #[test]
    fn hostile_bytes_never_panic() {
        let mut x: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut buf = Vec::new();
        for i in 0..20_000 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            buf.clear();
            let len = (x % 80) as usize;
            for j in 0..len {
                buf.push((x >> (j % 8 * 8)) as u8 ^ j as u8);
            }
            if let Some(b) = buf.first_mut() {
                *b = [kind::OPEN, kind::JOIN, kind::JOINED, kind::DATA, kind::SEALED][i % 5];
            }
            if buf.len() > 1 {
                buf[1] = VERSION;
            }
            let _ = ToRelay::decode(&buf);
            let _ = FromRelay::decode(&buf);
            let _ = PeerHeader::read(&buf);
        }
        assert_eq!(FromRelay::decode(&vec![kind::DATA; MAX_DATAGRAM + 1]), None);
    }
}
