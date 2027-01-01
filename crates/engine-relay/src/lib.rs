//! The relay and meeting point for players who connect by join code (decision 0570).
//!
//! A game maker runs the `sproutyard-relay` program on any machine with a public address.
//! Players open rooms, join them with a room number and a tag from the join code, and send
//! each other datagrams through it when their home routers do not allow a direct path. What
//! it forwards is sealed end to end ([`engine_net::meet`]); the relay never sees contents.
//!
//! [`Relay`] is the whole server as plain data: it never reads the clock, the socket or the
//! OS random source itself, so the one-process proofs drive it with virtual time. The binary
//! adds a UDP socket, the clock, a seed and a status line.
//!
//! Bounds (focus: limited memory): at most [`RelayConfig::max_rooms`] rooms of at most
//! [`engine_net::meet::MAX_MEMBERS`] members; members silent for
//! [`RelayConfig::idle_timeout`] are dropped; each member's forwarding is held to a byte rate
//! (token bucket); new rooms and joins share one rate. [`Relay::memory_bytes`] counts what
//! the tables hold.
//!
//! For C readers: [`Relay`] owns two hash tables by value (rooms by number, room numbers by
//! tag); a [`Room`] owns a small `Vec` of members. Nothing is shared or reference counted.
//! The socket is borrowed for each call (`&mut dyn Datagram`, a vtable call per send).
#![deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![deny(clippy::clone_on_ref_ptr)]

use engine_net::meet::{FromRelay, MAX_MEMBERS, MemberAddr, ROOM_BITS, Refusal, ToRelay, VERSION};
use engine_net::{Datagram, Micros, PeerId};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::collections::hash_map::DefaultHasher;
use std::hash::BuildHasherDefault;
use std::mem::size_of;

/// Fixed-key hashing: room numbers come from the relay's own random source, so nobody
/// chooses the keys, and a fixed hasher keeps runs repeatable.
type Fixed = BuildHasherDefault<DefaultHasher>;

/// Limits of a relay. The defaults suit a small game's own relay on a cheap server.
#[derive(Clone, Copy, Debug)]
pub struct RelayConfig {
    /// Rooms held at most; more `Open`s are refused as busy.
    pub max_rooms: usize,
    /// A member that has sent nothing for this long is dropped (players keep alive every
    /// 5 s, see `engine_net::code_link::KEEP_EVERY`).
    pub idle_timeout: Micros,
    /// Bytes per second each member may have forwarded; the host may send this much to each
    /// other member, as a session's frames all come from it (decision 0818).
    pub bytes_per_s: u32,
    /// Bytes a member may send at once above the rate (the host: to each other member).
    pub burst_bytes: u32,
    /// New rooms plus joins per second, all players together.
    pub joins_per_s: u32,
}

impl Default for RelayConfig {
    fn default() -> Self {
        Self {
            max_rooms: 10_000,
            idle_timeout: 30_000_000,
            bytes_per_s: 256 * 1024,
            burst_bytes: 256 * 1024,
            joins_per_s: 200,
        }
    }
}

/// Counters for the status line and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RelayStats {
    pub rooms: usize,
    pub members: usize,
    pub opened: u64,
    pub joined: u64,
    pub forwarded: u64,
    pub forwarded_bytes: u64,
    /// Datagrams over a member's rate.
    pub rate_dropped: u64,
    /// Refusals sent (wrong version, no room, full, busy) and unknown tokens.
    pub refused: u64,
    /// Datagrams that were not a relay message at all.
    pub malformed: u64,
    /// Members dropped for silence.
    pub expired: u64,
}

/// A refilling allowance (token bucket) in bytes or events.
#[derive(Clone, Copy, Debug)]
struct Bucket {
    left: u32,
    at: Micros,
}

impl Bucket {
    fn full(cap: u32, now: Micros) -> Self {
        Self { left: cap, at: now }
    }

    /// Takes `n` if there is room after refilling at `per_s` up to `cap`.
    fn take(&mut self, n: u32, per_s: u32, cap: u32, now: Micros) -> bool {
        let gained = now.saturating_sub(self.at).saturating_mul(u64::from(per_s)) / 1_000_000;
        if gained > 0 {
            self.left = (u64::from(self.left) + gained).min(u64::from(cap)) as u32;
            self.at = now;
        }
        if self.left >= n {
            self.left -= n;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Member {
    number: u8,
    public: PeerId,
    local: PeerId,
    token: u64,
    last_seen: Micros,
    bucket: Bucket,
}

/// One room: the tag joiners must bring and the members (number 0 is the host).
#[derive(Debug)]
pub struct Room {
    tag: u64,
    max: u8,
    members: Vec<Member>,
}

/// The relay. See the crate documentation.
pub struct Relay {
    config: RelayConfig,
    rooms: HashMap<u32, Room, Fixed>,
    by_tag: HashMap<u64, u32, Fixed>,
    seed: [u8; 32],
    draws: u64,
    joins: Bucket,
    next_sweep: Micros,
    stats: RelayStats,
    out: Vec<u8>,
}

impl Relay {
    /// `seed` must be secret random bytes in a real relay (tokens and room numbers come
    /// from it); tests pass a constant.
    pub fn new(config: RelayConfig, seed: [u8; 32]) -> Self {
        Self {
            config,
            rooms: HashMap::default(),
            by_tag: HashMap::default(),
            seed,
            draws: 0,
            joins: Bucket::full(config.joins_per_s, 0),
            next_sweep: 0,
            stats: RelayStats::default(),
            out: Vec::new(),
        }
    }

    fn draw(&mut self) -> u64 {
        let mut d = Sha256::new();
        d.update(self.seed);
        d.update(self.draws.to_le_bytes());
        self.draws += 1;
        let h: [u8; 32] = d.finalize().into();
        let mut b = [0u8; 8];
        b.copy_from_slice(&h[..8]);
        u64::from_le_bytes(b)
    }

    pub fn stats(&self) -> RelayStats {
        let mut s = self.stats;
        s.rooms = self.rooms.len();
        s.members = self.rooms.values().map(|r| r.members.len()).sum();
        s
    }

    /// Bytes held by the relay's tables (capacity, not just length): the memory bound the
    /// proofs check. The process adds its own fixed cost (code, stack, socket buffers).
    pub fn memory_bytes(&self) -> usize {
        let rooms = self.rooms.capacity() * (size_of::<(u32, Room)>() + 1);
        let tags = self.by_tag.capacity() * (size_of::<(u64, u32)>() + 1);
        let members: usize = self
            .rooms
            .values()
            .map(|r| r.members.capacity() * size_of::<Member>())
            .sum();
        size_of::<Self>() + rooms + tags + members + self.out.capacity()
    }

    fn send(&mut self, socket: &mut dyn Datagram, to: PeerId, msg: &FromRelay) {
        msg.encode(&mut self.out);
        // A failed send is a lost datagram; players resend what matters.
        let _ = socket.send_to(to, &self.out);
    }

    fn refuse(&mut self, socket: &mut dyn Datagram, to: PeerId, reason: Refusal) {
        self.stats.refused += 1;
        self.send(
            socket,
            to,
            &FromRelay::Refused {
                reason,
                version: VERSION,
            },
        );
    }

    /// Reads everything waiting on `socket` (at most `limit` datagrams, so a flood cannot
    /// starve the sweep), then drops silent members.
    pub fn poll(&mut self, now: Micros, socket: &mut dyn Datagram, limit: usize) -> usize {
        let mut n = 0;
        while n < limit {
            let Some((from, bytes)) = socket.recv_from() else {
                break;
            };
            self.handle(now, from, &bytes, socket);
            n += 1;
        }
        self.sweep(now, socket);
        n
    }

    /// Handles one datagram from `from`.
    pub fn handle(&mut self, now: Micros, from: PeerId, bytes: &[u8], socket: &mut dyn Datagram) {
        let msg = match ToRelay::decode(bytes) {
            Ok(Some(m)) => m,
            Ok(None) => {
                self.stats.malformed += 1;
                return;
            }
            Err(_) => return self.refuse(socket, from, Refusal::Version),
        };
        match msg {
            ToRelay::Open {
                tag,
                local,
                max_members,
            } => self.open(now, from, tag, local, max_members, socket),
            ToRelay::Join { room, tag, local } => self.join(now, from, room, tag, local, socket),
            ToRelay::Keep { room, token } => {
                // An unknown token tells a player its room is gone (the relay restarted, or it
                // was silent too long), so it stops waiting.
                if self.member_mut(room, token, from, now).is_none() {
                    self.refuse(socket, from, Refusal::NoRoom);
                }
            }
            ToRelay::Send {
                room,
                token,
                to,
                payload,
            } => self.forward(now, from, room, token, to, payload, socket),
            ToRelay::Leave { room, token } => {
                if let Some(number) = self.member_mut(room, token, from, now).map(|m| m.number) {
                    self.remove(room, number, socket);
                }
            }
        }
    }

    /// The member with `token` in `room`, marked as heard from at `from`.
    fn member_mut(&mut self, room: u32, token: u64, from: PeerId, now: Micros) -> Option<&mut Member> {
        let m = self
            .rooms
            .get_mut(&room)?
            .members
            .iter_mut()
            .find(|m| m.token == token)?;
        m.last_seen = now;
        // A home router may move a player to another port; the token proves it is them.
        m.public = from;
        Some(m)
    }

    fn open(
        &mut self,
        now: Micros,
        from: PeerId,
        tag: u64,
        local: PeerId,
        max: u8,
        socket: &mut dyn Datagram,
    ) {
        // A resent `Open` whose answer was lost: answer again.
        if let Some(&room) = self.by_tag.get(&tag)
            && let Some(m) = self.rooms.get(&room).and_then(|r| r.members.first())
            && m.public == from
        {
            let token = m.token;
            return self.send(
                socket,
                from,
                &FromRelay::Opened {
                    room,
                    token,
                    public: from,
                },
            );
        }
        if self.rooms.len() >= self.config.max_rooms
            || self.by_tag.contains_key(&tag)
            || !self
                .joins
                .take(1, self.config.joins_per_s, self.config.joins_per_s, now)
        {
            return self.refuse(socket, from, Refusal::Busy);
        }
        let mask = (1u64 << ROOM_BITS) - 1;
        let mut room = None;
        for _ in 0..32 {
            let r = (self.draw() & mask) as u32;
            if r != 0 && !self.rooms.contains_key(&r) {
                room = Some(r);
                break;
            }
        }
        let Some(room) = room else {
            return self.refuse(socket, from, Refusal::Busy);
        };
        let token = self.draw();
        let mut members = Vec::with_capacity(2);
        members.push(Member {
            number: 0,
            public: from,
            local,
            token,
            last_seen: now,
            bucket: Bucket::full(self.config.burst_bytes, now),
        });
        self.rooms.insert(
            room,
            Room {
                tag,
                max: max.clamp(2, MAX_MEMBERS as u8),
                members,
            },
        );
        self.by_tag.insert(tag, room);
        self.stats.opened += 1;
        self.send(
            socket,
            from,
            &FromRelay::Opened {
                room,
                token,
                public: from,
            },
        );
    }

    fn join(
        &mut self,
        now: Micros,
        from: PeerId,
        room: u32,
        tag: u64,
        local: PeerId,
        socket: &mut dyn Datagram,
    ) {
        let Some(r) = self.rooms.get(&room).filter(|r| r.tag == tag) else {
            // Wrong number and wrong tag look the same, so codes cannot be probed by halves.
            return self.refuse(socket, from, Refusal::NoRoom);
        };
        // A resent `Join` from a member already in: the same answer.
        let existing = r
            .members
            .iter()
            .find(|m| m.public == from)
            .map(|m| (m.number, m.token));
        let (number, token) = match existing {
            Some(e) => e,
            None => {
                if r.members.len() >= usize::from(r.max) {
                    return self.refuse(socket, from, Refusal::Full);
                }
                if !self
                    .joins
                    .take(1, self.config.joins_per_s, self.config.joins_per_s, now)
                {
                    return self.refuse(socket, from, Refusal::Busy);
                }
                let Some(number) = (1..r.max).find(|n| !r.members.iter().any(|m| m.number == *n)) else {
                    return self.refuse(socket, from, Refusal::Full);
                };
                let token = self.draw();
                let member = Member {
                    number,
                    public: from,
                    local,
                    token,
                    last_seen: now,
                    bucket: Bucket::full(self.config.burst_bytes, now),
                };
                // Tell everyone already in before the newcomer starts its handshakes.
                let others: Vec<PeerId> = match self.rooms.get_mut(&room) {
                    Some(r) => {
                        r.members.push(member);
                        r.members
                            .iter()
                            .filter(|m| m.number != number)
                            .map(|m| m.public)
                            .collect()
                    }
                    None => return,
                };
                let note = FromRelay::Peer(MemberAddr {
                    member: number,
                    public: from,
                    local,
                });
                for to in others {
                    self.send(socket, to, &note);
                }
                self.stats.joined += 1;
                (number, token)
            }
        };
        let members: Vec<MemberAddr> = match self.rooms.get(&room) {
            Some(r) => r
                .members
                .iter()
                .filter(|m| m.number != number)
                .map(|m| MemberAddr {
                    member: m.number,
                    public: m.public,
                    local: m.local,
                })
                .collect(),
            None => return,
        };
        self.send(
            socket,
            from,
            &FromRelay::Joined {
                room,
                token,
                member: number,
                public: from,
                members,
            },
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn forward(
        &mut self,
        now: Micros,
        from: PeerId,
        room: u32,
        token: u64,
        to: u8,
        payload: &[u8],
        socket: &mut dyn Datagram,
    ) {
        let (per_s, cap) = (self.config.bytes_per_s, self.config.burst_bytes);
        let others = self
            .rooms
            .get(&room)
            .map_or(1, |r| (r.members.len() as u32).saturating_sub(1).max(1));
        let Some(sender) = self.member_mut(room, token, from, now) else {
            return self.refuse(socket, from, Refusal::NoRoom);
        };
        let size = payload.len() as u32 + 2;
        let share = if sender.number == 0 { others } else { 1 };
        if !sender
            .bucket
            .take(size, per_s.saturating_mul(share), cap.saturating_mul(share), now)
        {
            self.stats.rate_dropped += 1;
            return;
        }
        let number = sender.number;
        let Some(target) = self
            .rooms
            .get(&room)
            .and_then(|r| r.members.iter().find(|m| m.number == to && to != number))
            .map(|m| m.public)
        else {
            self.stats.malformed += 1;
            return;
        };
        self.stats.forwarded += 1;
        self.stats.forwarded_bytes += u64::from(size);
        self.send(
            socket,
            target,
            &FromRelay::Data {
                from: number,
                payload,
            },
        );
    }

    /// Removes a member and tells the others; a host leaving closes the room.
    fn remove(&mut self, room: u32, number: u8, socket: &mut dyn Datagram) {
        let Some(r) = self.rooms.get_mut(&room) else {
            return;
        };
        r.members.retain(|m| m.number != number);
        let others: Vec<PeerId> = r.members.iter().map(|m| m.public).collect();
        let close = number == 0 || r.members.is_empty();
        if close {
            let tag = r.tag;
            self.rooms.remove(&room);
            self.by_tag.remove(&tag);
        }
        for to in others {
            self.send(socket, to, &FromRelay::Gone { member: number });
        }
    }

    /// Drops members silent for longer than the idle time-out (at most once a second).
    pub fn sweep(&mut self, now: Micros, socket: &mut dyn Datagram) {
        if now < self.next_sweep {
            return;
        }
        self.next_sweep = now + 1_000_000;
        let timeout = self.config.idle_timeout;
        let mut silent: Vec<(u32, u8)> = Vec::new();
        for (&id, r) in &self.rooms {
            for m in &r.members {
                if now.saturating_sub(m.last_seen) > timeout {
                    silent.push((id, m.number));
                }
            }
        }
        // Room order from a hash table: sort so runs are repeatable.
        silent.sort_unstable();
        for (room, number) in silent {
            self.stats.expired += 1;
            self.remove(room, number, socket);
        }
        // Give memory back after a busy hour: tables shrink when mostly empty.
        if self.rooms.capacity() > 64 && self.rooms.len() * 4 < self.rooms.capacity() {
            self.rooms.shrink_to(self.rooms.len() * 2);
            self.by_tag.shrink_to(self.by_tag.len() * 2);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_refills_at_its_rate() {
        let mut b = Bucket::full(1000, 0);
        assert!(b.take(1000, 1000, 1000, 0));
        assert!(!b.take(1, 1000, 1000, 0));
        assert!(b.take(500, 1000, 1000, 500_000));
        assert!(!b.take(1, 1000, 1000, 500_000));
        assert!(b.take(1000, 1000, 1000, 10_000_000));
    }

    #[test]
    fn member_and_room_sizes_stay_small() {
        // The memory bound in the proofs rests on these.
        assert!(size_of::<Member>() <= 64, "{}", size_of::<Member>());
        assert!(size_of::<(u32, Room)>() <= 48, "{}", size_of::<(u32, Room)>());
    }
}
