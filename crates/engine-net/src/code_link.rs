//! Connecting by join code without a store (decisions 0570 and 0571): a [`Datagram`]
//! backend that meets other players through a relay, handshakes with each of them, tries a
//! direct path through both home routers and falls back to the relay when there is none.
//! Wrap it in [`crate::Endpoint`] like any datagram source; sessions above it do not change.
//!
//! The host calls [`CodeLink::host`] and shows [`CodeLink::code`] once the link is
//! [`LinkState::Ready`]; others call [`CodeLink::join`] with that code. The relay learns
//! the room number and a tag derived from the code's secret; the secret itself keys the
//! Noise handshake ([`crate::noise`]), so the relay cannot read or change what it forwards.
//!
//! Every member handshakes with every other one (the newer member starts), so lockstep
//! (star) and rollback (mesh) sessions both work. Peer ids above this link are member
//! numbers plus one: the host is `PeerId(1)`.
//!
//! A relay that restarts forgets its rooms (decision 0818). The link then asks for a new room
//! by itself: a host stays [`LinkState::Ready`], [`CodeLink::code`] is `None` until the new
//! room is open and a new code from then on, and players with a direct path play on without
//! noticing. Those who were reached through the relay are gone and join again.
//!
//! Like the rest of the crate it never reads the clock; [`KeySource`] is the only door to
//! the OS random source, and tests pass a fixed seed instead.
//!
//! For C readers: [`CodeLink`] owns its socket `D` by value (no pointer to it elsewhere), a
//! small `Vec` of [`Remote`]s (at most 15, one per other member, each owning its session
//! keys by value) and two bounded queues. Sending reuses one scratch buffer.

use crate::meet::{
    FromRelay, JoinCode, MAX_MEMBERS, MAX_PAYLOAD, MemberAddr, PeerHeader, Refusal, ToRelay, VERSION, kind,
};
use crate::noise::{HELLO_LEN, Initiator, Responder, Session, WELCOME_LEN};
use crate::transport::{Datagram, Micros, NetError, PeerId, codes};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;

/// Resend `Open`/`Join` this often until the relay answers.
pub const CONTROL_RESEND: Micros = 500_000;
/// Give up on a relay that has not answered for this long.
pub const GIVE_UP: Micros = 10_000_000;
/// Tell the relay we are here this often (it forgets members after 30 s; routers forget
/// mappings after 30 s or more).
pub const KEEP_EVERY: Micros = 5_000_000;
/// Resend an unanswered handshake this often.
pub const HANDSHAKE_RESEND: Micros = 500_000;
/// Direct probes: fast at first, then slow while only the relay works.
pub const PROBE_FAST: Micros = 250_000;
pub const PROBE_FAST_FOR: Micros = 5_000_000;
pub const PROBE_SLOW: Micros = 2_000_000;
/// While direct: a probe every second keeps both routers' mappings open.
pub const PROBE_KEEP: Micros = 1_000_000;
/// A direct path silent this long is dropped; traffic goes back to the relay.
pub const DIRECT_LOST: Micros = 3_500_000;
/// Received datagrams waiting for [`Datagram::recv_from`]; older ones are dropped.
pub const INBOX: usize = 1024;
/// Datagrams to a member whose handshake is not done yet.
pub const PENDING: usize = 64;

/// While a host asks for a new room: a resend this often, for as long as it takes.
pub const REOPEN_RESEND: Micros = 2_000_000;
/// A player of a room the relay forgot, whose direct path is gone too, is dropped after this.
pub const STRAY_LOST: Micros = 30_000_000;

const APP: u8 = 0;
const PROBE: u8 = 1;
const PROBE_ACK: u8 = 2;

/// Fresh secret bytes for keys: SHA-256 of a 32-byte seed and a counter. Seed it from the OS
/// ([`KeySource::from_os`]) in a game, from a constant in a test.
pub struct KeySource {
    seed: [u8; 32],
    n: u64,
}

impl KeySource {
    pub fn new(seed: [u8; 32]) -> Self {
        Self { seed, n: 0 }
    }

    /// Seeds from the operating system's random source.
    pub fn from_os() -> Result<Self, NetError> {
        let mut seed = [0u8; 32];
        getrandom::fill(&mut seed)
            .map_err(|e| NetError::new(codes::IO, format!("no OS random source: {e}")))?;
        Ok(Self::new(seed))
    }

    pub fn next_key(&mut self) -> [u8; 32] {
        let mut d = Sha256::new();
        d.update(b"sproutyard-join-keys");
        d.update(self.seed);
        d.update(self.n.to_le_bytes());
        self.n += 1;
        d.finalize().into()
    }
}

/// The handshake key of a code's secret.
fn psk_of(secret: u128) -> [u8; 32] {
    let mut d = Sha256::new();
    d.update(b"sproutyard-join-psk");
    d.update(secret.to_le_bytes());
    d.finalize().into()
}

/// What the relay checks a joiner against: 64 bits of another hash of the secret. Guessing a
/// room number alone does not get a stranger into a room.
fn tag_of(secret: u128) -> u64 {
    let mut d = Sha256::new();
    d.update(b"sproutyard-join-tag");
    d.update(secret.to_le_bytes());
    let h: [u8; 32] = d.finalize().into();
    let mut t = [0u8; 8];
    t.copy_from_slice(&h[..8]);
    u64::from_le_bytes(t)
}

fn prologue(room: u32, initiator: u8, responder: u8) -> [u8; 23] {
    let mut p = [0u8; 23];
    p[..16].copy_from_slice(b"sproutyard-join/");
    p[16] = VERSION;
    p[17..21].copy_from_slice(&room.to_le_bytes());
    p[21] = initiator;
    p[22] = responder;
    p
}

/// Where a link stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinkState {
    /// Host: waiting for the relay to open a room.
    Opening,
    /// Guest: waiting for the relay to let us in.
    Joining,
    /// In the room; handshakes with members run by themselves.
    Ready,
    /// [`CodeLink::leave`] was called.
    Closed,
    /// A stable code: `net.join.unreachable` (no answer, or busy, for [`GIVE_UP`]),
    /// `net.join.closed` (the host left), or a relay refusal ([`Refusal::code`]). For a player
    /// in a room, `net.join.no_room`: the relay forgot it and no direct path is left.
    Failed(&'static str),
}

/// How datagrams to one member travel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Path {
    /// Not handshaken yet; datagrams wait (at most [`PENDING`]).
    Handshake,
    /// Through the relay.
    Relay,
    /// Straight to the member's address.
    Direct,
}

/// Counters for reports and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkStats {
    pub sent_direct: u64,
    pub sent_relay: u64,
    pub received_direct: u64,
    pub received_relay: u64,
    /// Peer packets that failed a tag, a replay check or a handshake (tampered, forged, a
    /// wrong code). Dropped without an answer.
    pub refused: u64,
    /// Datagrams dropped because a queue was full or a peer was unknown.
    pub dropped: u64,
}

enum Shake {
    /// Nothing sent (we answer, or we start on the next tick).
    Idle,
    /// Our first message is out; `init` is taken when the answer arrives.
    Sent {
        init: Option<Initiator>,
        hello: Vec<u8>,
        next: Micros,
    },
    Done,
}

/// One other member of the room.
struct Remote {
    addr: MemberAddr,
    /// The room it is a member of: an earlier one than the link's when the relay forgot that
    /// one and this member plays on over its direct path (a host only).
    room: u32,
    /// Its id above this link: the member number plus one, plus a multiple of
    /// [`MAX_MEMBERS`] while a member of an earlier room holds that one.
    id: PeerId,
    shake: Shake,
    /// As responder: the last first message and our answer, to answer a resend the same way.
    answered: Option<(Vec<u8>, Vec<u8>)>,
    session: Option<Session>,
    direct: Option<PeerId>,
    direct_heard: Micros,
    probing_since: Micros,
    next_probe: Micros,
    pending: VecDeque<Vec<u8>>,
}

impl Remote {
    fn new(addr: MemberAddr, room: u32, id: PeerId) -> Self {
        Self {
            addr,
            room,
            id,
            shake: Shake::Idle,
            answered: None,
            session: None,
            direct: None,
            direct_heard: 0,
            probing_since: 0,
            next_probe: 0,
            pending: VecDeque::new(),
        }
    }
}

/// A by-code connection to a room on a relay. See the module documentation.
pub struct CodeLink<D: Datagram> {
    socket: D,
    relay: PeerId,
    keys: KeySource,
    secret: u128,
    psk: [u8; 32],
    tag: u64,
    room: u32,
    token: u64,
    me: u8,
    max_members: u8,
    state: LinkState,
    /// The relay forgot our room. A host is asking for a new one; a player has nothing to ask
    /// for and lives on its direct paths.
    roomless: bool,
    /// Every datagram goes through the relay ([`CodeLink::relay_only`]).
    relay_only: bool,
    started: Option<Micros>,
    next_control: Micros,
    now: Micros,
    remotes: Vec<Remote>,
    inbox: VecDeque<(PeerId, Vec<u8>)>,
    stats: LinkStats,
    /// Scratch buffers reused for every packet (no allocation per send in steady state).
    out: Vec<u8>,
    wrap: Vec<u8>,
}

impl<D: Datagram> CodeLink<D> {
    fn with(
        socket: D,
        relay: PeerId,
        mut keys: KeySource,
        secret: Option<JoinCode>,
        max_members: u8,
    ) -> Self {
        let (state, room, secret) = match secret {
            Some(c) => (LinkState::Joining, c.room, c.secret),
            None => {
                let k = keys.next_key();
                let mut s = [0u8; 16];
                s[..10].copy_from_slice(&k[..10]);
                (
                    LinkState::Opening,
                    0,
                    JoinCode::new(0, u128::from_le_bytes(s)).secret,
                )
            }
        };
        Self {
            socket,
            relay,
            keys,
            secret,
            psk: psk_of(secret),
            tag: tag_of(secret),
            room,
            token: 0,
            me: 0,
            max_members: max_members.clamp(2, MAX_MEMBERS as u8),
            state,
            roomless: false,
            relay_only: false,
            started: None,
            next_control: 0,
            now: 0,
            remotes: Vec::new(),
            inbox: VecDeque::new(),
            stats: LinkStats::default(),
            out: Vec::new(),
            wrap: Vec::new(),
        }
    }

    /// Opens a new room on `relay` for at most `max_members` players (2 to 16).
    pub fn host(socket: D, relay: PeerId, max_members: u8, keys: KeySource) -> Self {
        Self::with(socket, relay, keys, None, max_members)
    }

    /// Joins the room of `code` on `relay`.
    pub fn join(socket: D, relay: PeerId, code: JoinCode, keys: KeySource) -> Self {
        Self::with(socket, relay, keys, Some(code), MAX_MEMBERS as u8)
    }

    /// Never tries a direct path and ignores the others' tries: for tests, and for a network
    /// where direct paths are found and then fail. Call it before the first tick.
    pub fn relay_only(mut self) -> Self {
        self.relay_only = true;
        self
    }

    pub fn state(&self) -> LinkState {
        self.state
    }

    /// The code to show other players: known once a host's room is open. It changes when the
    /// relay forgot the room and opened another, and is `None` in between.
    pub fn code(&self) -> Option<JoinCode> {
        match self.state {
            LinkState::Opening => None,
            _ if self.roomless => None,
            _ => Some(JoinCode::new(self.room, self.secret)),
        }
    }

    /// Whether this member is of a room the relay forgot and its direct path is gone too.
    fn stray(&self, r: &Remote) -> bool {
        r.direct.is_none() && (self.roomless || r.room != self.room)
    }

    /// Members we have a session with and a way to, in the order they came.
    pub fn peers(&self) -> Vec<PeerId> {
        self.remotes
            .iter()
            .filter(|r| r.session.is_some() && !self.stray(r))
            .map(|r| r.id)
            .collect()
    }

    /// How datagrams to `peer` travel now; `None` for an unknown peer and one there is no way to
    /// since the relay restarted.
    pub fn path(&self, peer: PeerId) -> Option<Path> {
        let r = self.remote(peer).filter(|r| !self.stray(r))?;
        Some(match (&r.session, r.direct) {
            (None, _) => Path::Handshake,
            (Some(_), Some(_)) => Path::Direct,
            (Some(_), None) => Path::Relay,
        })
    }

    pub fn stats(&self) -> LinkStats {
        self.stats
    }

    pub fn socket(&self) -> &D {
        &self.socket
    }

    /// Leaves the room (the relay tells the others; a host's leaving closes the room).
    pub fn leave(&mut self) {
        if self.state == LinkState::Ready {
            self.send_relay(&ToRelay::Leave {
                room: self.room,
                token: self.token,
            });
        }
        self.state = LinkState::Closed;
    }

    fn remote(&self, peer: PeerId) -> Option<&Remote> {
        self.remotes.iter().find(|r| r.id == peer)
    }

    /// The member with this number in `room`.
    fn index_of(&self, room: u32, member: u8) -> Option<usize> {
        self.remotes
            .iter()
            .position(|r| r.addr.member == member && r.room == room)
    }

    /// The id for a new member: its number plus one, unless a player of an earlier room has it.
    fn free_id(&self, member: u8) -> PeerId {
        let mut id = PeerId(u64::from(member) + 1);
        // Ends: every step past a taken id uses up one of the few remotes.
        while self.remotes.iter().any(|r| r.id == id) {
            id.0 += MAX_MEMBERS as u64;
        }
        id
    }

    fn send_relay(&mut self, msg: &ToRelay) {
        let mut buf = std::mem::take(&mut self.wrap);
        msg.encode(&mut buf);
        // A send that fails is a lost datagram; timers resend what matters.
        let _ = self.socket.send_to(self.relay, &buf);
        self.wrap = buf;
    }

    /// Sends the peer packet in `self.out` to member `to`, straight to `direct` or through
    /// the relay.
    fn send_out(&mut self, to: u8, direct: Option<PeerId>) {
        let packet = std::mem::take(&mut self.out);
        match direct {
            Some(addr) => {
                self.stats.sent_direct += 1;
                let _ = self.socket.send_to(addr, &packet);
            }
            None => {
                self.stats.sent_relay += 1;
                self.send_relay(&ToRelay::Send {
                    room: self.room,
                    token: self.token,
                    to,
                    payload: &packet,
                });
            }
        }
        self.out = packet;
    }

    fn header(&mut self, kind: u8, room: u32, to: u8) {
        self.out.clear();
        PeerHeader {
            kind,
            room,
            from: self.me,
            to,
        }
        .write(&mut self.out);
    }

    /// Seals `[inner] + data` for remote `i` and sends it by `via` (or the best path).
    fn seal_to(&mut self, i: usize, inner: u8, data: &[u8], via: Option<Option<PeerId>>) {
        let Some(r) = self.remotes.get(i) else { return };
        let (member, room) = (r.addr.member, r.room);
        let via = via.unwrap_or(r.direct);
        if via.is_none() && (self.roomless || room != self.room) {
            // The relay does not know the room this member is in; the number may be another
            // player's in the new one.
            self.stats.dropped += 1;
            return;
        }
        self.header(kind::SEALED, room, member);
        let mut plain = std::mem::take(&mut self.wrap);
        plain.clear();
        plain.push(inner);
        plain.extend_from_slice(data);
        let Some(session) = self.remotes.get_mut(i).and_then(|r| r.session.as_mut()) else {
            self.wrap = plain;
            return;
        };
        let mut ad = [0u8; PeerHeader::LEN];
        ad.copy_from_slice(&self.out[..PeerHeader::LEN]);
        session.seal(&ad, &plain, &mut self.out);
        self.wrap = plain;
        self.send_out(member, via);
    }

    fn add_remote(&mut self, addr: MemberAddr) -> Option<usize> {
        if addr.member == self.me || usize::from(addr.member) >= MAX_MEMBERS {
            return None;
        }
        match self.index_of(self.room, addr.member) {
            Some(i) => {
                // Same member number: the addresses can change (a new player in a freed slot).
                if self.remotes[i].addr.public != addr.public && addr.public != PeerId(0) {
                    self.remotes[i] = Remote::new(addr, self.room, self.remotes[i].id);
                }
                if self.remotes[i].addr.public == PeerId(0) {
                    self.remotes[i].addr = addr;
                }
                Some(i)
            }
            None => {
                let id = self.free_id(addr.member);
                self.remotes.push(Remote::new(addr, self.room, id));
                Some(self.remotes.len() - 1)
            }
        }
    }

    /// The relay forgot our room (it restarted, or did not hear from us for too long).
    fn room_lost(&mut self, why: &'static str) {
        if self.roomless {
            return;
        }
        // Without the relay only a direct path still reaches anyone.
        self.remotes.retain(|r| r.session.is_some() && r.direct.is_some());
        if self.me != 0 && self.remotes.is_empty() {
            self.state = LinkState::Failed(why);
            return;
        }
        self.roomless = true;
        self.next_control = self.now;
    }

    fn session_ready(&mut self, i: usize) {
        let now = self.now;
        if let Some(r) = self.remotes.get_mut(i) {
            r.probing_since = now;
            r.next_probe = now;
        }
        while let Some(data) = self.remotes.get_mut(i).and_then(|r| r.pending.pop_front()) {
            self.seal_to(i, APP, &data, None);
        }
    }

    fn handle_relay(&mut self, bytes: &[u8]) {
        let Some(msg) = FromRelay::decode(bytes) else {
            self.stats.dropped += 1;
            return;
        };
        match msg {
            FromRelay::Opened { room, token, .. }
                if self.state == LinkState::Opening
                    || (self.state == LinkState::Ready && self.roomless && self.me == 0) =>
            {
                self.room = room;
                self.token = token;
                self.me = 0;
                self.roomless = false;
                self.state = LinkState::Ready;
                self.next_control = self.now + KEEP_EVERY;
            }
            FromRelay::Joined {
                token,
                member,
                members,
                ..
            } if self.state == LinkState::Joining => {
                self.token = token;
                self.me = member;
                self.state = LinkState::Ready;
                self.next_control = self.now + KEEP_EVERY;
                for m in members {
                    self.add_remote(m);
                }
            }
            FromRelay::Peer(m) if self.state == LinkState::Ready => {
                self.add_remote(m);
            }
            FromRelay::Data { from, payload } => {
                // The relay's copy of a peer packet: same handling, no direct address. The
                // relay vouches for the sender's member number, so a member cannot speak
                // for another one even in a handshake.
                // The room is checked too: a number is vouched for in this room only.
                if payload.get(6) != Some(&from)
                    || PeerHeader::read(payload).is_none_or(|(h, _)| h.room != self.room)
                {
                    self.stats.dropped += 1;
                    return;
                }
                let payload = payload.to_vec(); // Owned: `self` is borrowed mutably next.
                self.handle_peer(&payload, None);
            }
            FromRelay::Gone { member } => {
                if let Some(i) = self.index_of(self.room, member) {
                    self.remotes.remove(i);
                }
                // The host left and the relay closed the room. Players with a direct path play
                // on (one of them may host now, decision 0817).
                if member == 0 && self.me != 0 {
                    self.room_lost("net.join.closed");
                }
            }
            // Busy is for a moment: keep asking until `GIVE_UP`.
            FromRelay::Refused {
                reason: Refusal::Busy,
                ..
            } => {}
            FromRelay::Refused {
                reason: Refusal::NoRoom,
                ..
            } if self.state == LinkState::Ready => self.room_lost(Refusal::NoRoom.code()),
            FromRelay::Refused { reason, .. }
                if matches!(self.state, LinkState::Opening | LinkState::Joining) =>
            {
                self.state = LinkState::Failed(reason.code());
            }
            _ => {}
        }
    }

    fn handle_peer(&mut self, bytes: &[u8], direct: Option<PeerId>) {
        let Some((h, body)) = PeerHeader::read(bytes) else {
            self.stats.dropped += 1;
            return;
        };
        if self.state != LinkState::Ready || h.to != self.me || h.from == self.me {
            self.stats.dropped += 1;
            return;
        }
        let i = match self.index_of(h.room, h.from) {
            Some(i) => i,
            // A first message can beat the relay's notice about its sender.
            None if h.kind == kind::HELLO && direct.is_none() && h.room == self.room => {
                match self.add_remote(MemberAddr {
                    member: h.from,
                    public: PeerId(0),
                    local: PeerId(0),
                }) {
                    Some(i) => i,
                    None => return,
                }
            }
            None => {
                self.stats.dropped += 1;
                return;
            }
        };
        match h.kind {
            // Handshakes go through the relay, which vouches for the sender's number. Straight
            // from an address, any member could make one in another's name (decision 0775).
            kind::HELLO | kind::WELCOME if direct.is_some() => self.stats.dropped += 1,
            kind::HELLO => self.on_hello(i, h, body),
            kind::WELCOME => self.on_welcome(i, body),
            _ => self.on_sealed(i, bytes, direct),
        }
    }

    fn on_hello(&mut self, i: usize, h: PeerHeader, body: &[u8]) {
        // The newer member starts; a first message from an older one is out of turn.
        if h.from < self.me || body.len() != HELLO_LEN {
            self.stats.refused += 1;
            return;
        }
        let resend = match &self.remotes[i].answered {
            Some((hello, welcome)) if hello.as_slice() == body => Some(welcome.clone()), // One 48-byte copy: `self` is borrowed again to send it.
            _ => None,
        };
        let welcome = match resend {
            Some(w) => w,
            None => {
                let e = self.keys.next_key();
                match Responder::answer(&self.psk, e, &prologue(self.room, h.from, self.me), body) {
                    Ok((session, welcome)) => {
                        let r = &mut self.remotes[i];
                        r.session = Some(session);
                        r.direct = None;
                        r.shake = Shake::Done;
                        r.answered = Some((body.to_vec(), welcome.clone())); // Kept to answer a resend; the original goes out below.
                        self.session_ready(i);
                        welcome
                    }
                    Err(_) => {
                        self.stats.refused += 1;
                        return;
                    }
                }
            }
        };
        self.header(kind::WELCOME, self.room, h.from);
        self.out.extend_from_slice(&welcome);
        self.send_out(h.from, None);
    }

    fn on_welcome(&mut self, i: usize, body: &[u8]) {
        if body.len() != WELCOME_LEN {
            self.stats.refused += 1;
            return;
        }
        let r = &mut self.remotes[i];
        let Shake::Sent { init, .. } = &mut r.shake else {
            return; // A resent answer to a finished handshake.
        };
        let Some(init) = init.take() else { return };
        match init.finish(body) {
            Ok(session) => {
                r.session = Some(session);
                r.shake = Shake::Done;
                self.session_ready(i);
            }
            Err(_) => {
                // Start again with a new key on the next tick.
                r.shake = Shake::Idle;
                self.stats.refused += 1;
            }
        }
    }

    fn on_sealed(&mut self, i: usize, packet: &[u8], direct: Option<PeerId>) {
        let now = self.now;
        // With `relay_only` no address counts as a way to a member.
        let direct = direct.filter(|_| !self.relay_only);
        let r = &mut self.remotes[i];
        let Some(session) = r.session.as_mut() else {
            self.stats.dropped += 1;
            return;
        };
        let (ad, sealed) = packet.split_at(PeerHeader::LEN);
        let plain = match session.open(ad, sealed) {
            Ok(p) => p,
            Err(_) => {
                self.stats.refused += 1;
                return;
            }
        };
        match direct {
            Some(a) => {
                self.stats.received_direct += 1;
                if r.direct == Some(a) {
                    r.direct_heard = now;
                }
            }
            None => self.stats.received_relay += 1,
        }
        let Some((&inner, data)) = plain.split_first() else {
            return;
        };
        match inner {
            APP => {
                if self.inbox.len() >= INBOX {
                    self.inbox.pop_front();
                    self.stats.dropped += 1;
                }
                self.inbox.push_back((r.id, data.to_vec()));
            }
            PROBE => {
                if let Some(a) = direct {
                    // Answer where it came from: that address works in at least one way.
                    let echo = data.to_vec(); // Four bytes; `self` is borrowed again to send.
                    self.seal_to(i, PROBE_ACK, &echo, Some(Some(a)));
                }
            }
            PROBE_ACK => {
                if let Some(a) = direct {
                    r.direct = Some(a);
                    r.direct_heard = now;
                }
            }
            _ => {}
        }
    }

    fn run_timers(&mut self) {
        let now = self.now;
        match self.state {
            LinkState::Opening | LinkState::Joining => {
                let started = self.started.unwrap_or(now);
                if now.saturating_sub(started) > GIVE_UP {
                    self.state = LinkState::Failed("net.join.unreachable");
                    return;
                }
                if now >= self.next_control {
                    let local = self.socket.local();
                    let msg = if self.state == LinkState::Opening {
                        ToRelay::Open {
                            tag: self.tag,
                            local,
                            max_members: self.max_members,
                        }
                    } else {
                        ToRelay::Join {
                            room: self.room,
                            tag: self.tag,
                            local,
                        }
                    };
                    self.send_relay(&msg);
                    self.next_control = now + CONTROL_RESEND;
                }
            }
            LinkState::Ready => {
                if now >= self.next_control {
                    match (self.roomless, self.me) {
                        (false, _) => {
                            self.send_relay(&ToRelay::Keep {
                                room: self.room,
                                token: self.token,
                            });
                            self.next_control = now + KEEP_EVERY;
                        }
                        (true, 0) => {
                            let local = self.socket.local();
                            self.send_relay(&ToRelay::Open {
                                tag: self.tag,
                                local,
                                max_members: self.max_members,
                            });
                            self.next_control = now + REOPEN_RESEND;
                        }
                        (true, _) => {}
                    }
                }
                let (room, roomless) = (self.room, self.roomless);
                self.remotes.retain(|r| {
                    let stray = roomless || r.room != room;
                    !stray || r.direct.is_some() || now.saturating_sub(r.probing_since) < STRAY_LOST
                });
                if roomless && self.me != 0 && self.remotes.is_empty() {
                    self.state = LinkState::Failed(Refusal::NoRoom.code());
                    return;
                }
                for i in 0..self.remotes.len() {
                    self.remote_timers(i);
                }
            }
            LinkState::Closed | LinkState::Failed(_) => {}
        }
    }

    fn remote_timers(&mut self, i: usize) {
        let now = self.now;
        let me = self.me;
        let Some(r) = self.remotes.get_mut(i) else { return };
        let member = r.addr.member;
        // Handshake: we start it when we are the newer member.
        match &mut r.shake {
            Shake::Idle if me > member => {
                let e = self.keys.next_key();
                let (init, hello) = Initiator::start(&self.psk, e, &prologue(self.room, me, member));
                r.shake = Shake::Sent {
                    init: Some(init),
                    hello,
                    next: now,
                };
            }
            _ => {}
        }
        if let Shake::Sent { hello, next, .. } = &mut r.shake
            && now >= *next
        {
            *next = now + HANDSHAKE_RESEND;
            let hello = hello.clone(); // 48 bytes; `self` is borrowed again to send.
            self.header(kind::HELLO, self.room, member);
            self.out.extend_from_slice(&hello);
            self.send_out(member, None);
            return;
        }
        let Some(r) = self.remotes.get_mut(i) else { return };
        if self.relay_only || r.session.is_none() || now < r.next_probe {
            return;
        }
        match r.direct {
            Some(_) if now.saturating_sub(r.direct_heard) > DIRECT_LOST => {
                r.direct = None;
                r.probing_since = now;
                r.next_probe = now + PROBE_FAST;
            }
            Some(a) => {
                r.next_probe = now + PROBE_KEEP;
                self.seal_to(i, PROBE, &[], Some(Some(a)));
            }
            None => {
                let fast = now.saturating_sub(r.probing_since) < PROBE_FAST_FOR;
                r.next_probe = now + if fast { PROBE_FAST } else { PROBE_SLOW };
                let (public, local) = (r.addr.public, r.addr.local);
                if public != PeerId(0) {
                    self.seal_to(i, PROBE, &[], Some(Some(public)));
                }
                if local != PeerId(0) && local != public {
                    self.seal_to(i, PROBE, &[], Some(Some(local)));
                }
            }
        }
    }
}

impl<D: Datagram> Datagram for CodeLink<D> {
    /// This member's peer id (member number plus one); `PeerId(0)` until the link is ready.
    fn local(&self) -> PeerId {
        match self.state {
            LinkState::Ready => PeerId(u64::from(self.me) + 1),
            _ => PeerId(0),
        }
    }

    fn send_to(&mut self, to: PeerId, bytes: &[u8]) -> Result<(), NetError> {
        if bytes.len() > MAX_PAYLOAD {
            return Err(NetError::new(
                codes::TOO_LARGE,
                format!(
                    "{} bytes over a by-code link; the limit is {MAX_PAYLOAD}",
                    bytes.len()
                ),
            ));
        }
        let i = self
            .remotes
            .iter()
            .position(|r| r.id == to)
            .ok_or_else(|| NetError::new(codes::UNKNOWN_PEER, format!("{to} is not in this room")))?;
        let r = &mut self.remotes[i];
        if r.session.is_none() {
            if r.pending.len() >= PENDING {
                r.pending.pop_front();
                self.stats.dropped += 1;
            }
            r.pending.push_back(bytes.to_vec());
            return Ok(());
        }
        self.seal_to(i, APP, bytes, None);
        Ok(())
    }

    fn recv_from(&mut self) -> Option<(PeerId, Vec<u8>)> {
        self.inbox.pop_front()
    }

    fn tick(&mut self, now: Micros) {
        self.now = now;
        if self.started.is_none() {
            self.started = Some(now);
        }
        self.socket.tick(now);
        while let Some((from, bytes)) = self.socket.recv_from() {
            if from == self.relay {
                self.handle_relay(&bytes);
            } else {
                self.handle_peer(&bytes, Some(from));
            }
        }
        self.run_timers();
    }
}
