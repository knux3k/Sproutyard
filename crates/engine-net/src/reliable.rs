//! [`Endpoint`]: reliability on top of any [`Datagram`] backend. Unreliable messages pass
//! straight through; reliable ones get a per-peer sequence number, are split into
//! datagram-sized fragments, resent until acknowledged and delivered once, in order.
//!
//! Datagram layout (first byte is the kind):
//! - `0` unreliable: channel u8, payload
//! - `3` reliable fragment: stream u32, base u32, seq u32, channel u8, flags u8 (bit 0: more
//!   fragments follow, bit 1: a message starts here), payload
//! - `4` ack: stream u32, next expected seq u32, bitmask u32 (bit i: seq next+1+i received)
//!
//! A stream is one side's reliable messages to one peer, from the first to the last before it
//! is forgotten (decision 0775). Its number is random, so a peer that comes back under the
//! same address is told from the old one, whose sequence numbers would otherwise make the new
//! first messages look like repeats. `base` is the lowest number the sender still keeps: a
//! receiver that forgot the sender picks its stream up there. `1` and `2` were the same without
//! streams, up to 0.8.

use crate::transport::{
    Datagram, Delivery, MAX_UNRELIABLE, Micros, NetError, Packet, PeerId, Transport, TransportStats, codes,
};
use crate::wire::{Reader, Writer};
use std::collections::{BTreeMap, VecDeque};

const UNRELIABLE: u8 = 0;
const FRAGMENT: u8 = 3;
const ACK: u8 = 4;
/// Where the base and the sequence number stand in a fragment's datagram.
const BASE_AT: usize = 5;
const SEQ_AT: usize = 9;
const MORE: u8 = 1;
const START: u8 = 2;
/// Payload bytes per reliable fragment.
const FRAGMENT_PAYLOAD: usize = 1100;
/// Fragments in flight per peer before new ones wait. About 53 KB: below the smallest common
/// OS receive buffer (64 KB on Windows), so a burst is not dropped whole by the receiver.
const WINDOW: usize = 48;
/// Resends per peer per poll, oldest first: a lossy link is not flooded by a timer burst.
const MAX_RESENDS: usize = 16;
const RTO_START: Micros = 200_000;
const RTO_MIN: Micros = 40_000;
const RTO_MAX: Micros = 2_000_000;
/// Reliable bytes buffered per peer before `send` refuses (a peer that never acks).
const MAX_QUEUED: usize = 64 << 20;
/// A peer silent this long is dropped with everything kept for it, whoever forgot to. Longer
/// than any session's time-out: it is for addresses no session ever took in.
pub const SILENT_FOR: Micros = 60_000_000;
/// Most peers kept. Past it the one silent longest makes room, strangers first.
const MAX_PEERS: usize = 1_024;
/// Datagrams read in one poll; the socket holds the rest for the next one.
const MAX_READS: usize = 4_096;
/// Ended streams remembered per peer, so their late datagrams are not taken for a new one.
const ENDED: usize = 4;
/// Default largest reliable message a peer may send us, rebuilt (see [`Endpoint::set_max_message`]).
pub const DEFAULT_MAX_MESSAGE: usize = 64 << 20;

struct Unacked {
    datagram: Vec<u8>,
    first_sent: Micros,
    last_sent: Micros,
    sends: u32,
}

/// A number no earlier stream to this peer had, but for one chance in four billion. Not a
/// secret, so the standard library's per-process random keys do.
fn new_stream() -> u32 {
    use std::hash::{BuildHasher, RandomState};
    RandomState::new().hash_one(0u8) as u32
}

struct Peer {
    // Sending side.
    stream: u32,
    next_seq: u32,
    unacked: BTreeMap<u32, Unacked>,
    queued: VecDeque<Vec<u8>>,
    queued_bytes: usize,
    srtt: Option<Micros>,
    // Receiving side.
    /// The peer's stream, once a fragment of it came.
    theirs: Option<u32>,
    /// Its streams before that one, latest last.
    ended: VecDeque<u32>,
    expected: u32,
    out_of_order: BTreeMap<u32, (u8, u8, Vec<u8>)>,
    partial: Vec<u8>,
    /// The message being rebuilt went over the size limit, or its start was missed: drop
    /// fragments until its last one.
    discarding: bool,
    ack_owed: bool,
    last_heard: Option<Micros>,
    /// When the peer was last heard, or else the first poll after it was sent to.
    alive: Option<Micros>,
}

impl Peer {
    fn new() -> Self {
        Self {
            stream: new_stream(),
            next_seq: 0,
            unacked: BTreeMap::new(),
            queued: VecDeque::new(),
            queued_bytes: 0,
            srtt: None,
            theirs: None,
            ended: VecDeque::new(),
            expected: 0,
            out_of_order: BTreeMap::new(),
            partial: Vec::new(),
            discarding: false,
            ack_owed: false,
            last_heard: None,
            alive: None,
        }
    }

    /// Follows the peer's stream `stream`, whose sender keeps `base` and later. False when
    /// it is one that ended: what is left of it on the way is not read.
    fn follow(&mut self, stream: u32, base: u32) -> bool {
        if self.theirs == Some(stream) {
            let missed = base.wrapping_sub(self.expected);
            if missed == 0 || missed > u32::MAX / 2 {
                return true;
            }
            // Acknowledged before this side forgot the peer: it will not be sent again.
            self.expected = base;
            self.out_of_order
                .retain(|s, _| s.wrapping_sub(base) <= u32::MAX / 2);
            self.partial = Vec::new();
            self.discarding = false;
            return true;
        }
        if self.ended.contains(&stream) {
            return false;
        }
        if let Some(old) = self.theirs.replace(stream) {
            if self.ended.len() == ENDED {
                self.ended.pop_front();
            }
            self.ended.push_back(old);
        }
        self.expected = base;
        self.out_of_order.clear();
        self.partial = Vec::new();
        self.discarding = false;
        true
    }

    /// Fragment `seq` as it leaves now, with the lowest number still kept in its header.
    fn leaving(&self, seq: u32) -> Option<Vec<u8>> {
        let base = *self.unacked.keys().next()?;
        // A copy: the kept one is sent again until it is acknowledged.
        let mut d = self.unacked.get(&seq)?.datagram.clone();
        d.get_mut(BASE_AT..SEQ_AT)?.copy_from_slice(&base.to_le_bytes());
        Some(d)
    }

    /// Drops what waits to be sent and starts a new stream.
    fn restart(&mut self) {
        self.stream = new_stream();
        self.next_seq = 0;
        self.unacked.clear();
        self.queued.clear();
        self.queued_bytes = 0;
    }

    fn rto(&self) -> Micros {
        self.srtt
            .map(|r| (r * 2 + 10_000).clamp(RTO_MIN, RTO_MAX))
            .unwrap_or(RTO_START)
    }
}

/// A [`Transport`] made from a datagram backend plus reliability.
pub struct Endpoint<D: Datagram> {
    socket: D,
    peers: BTreeMap<PeerId, Peer>,
    received: VecDeque<Packet>,
    now: Micros,
    stats: TransportStats,
    max_message: usize,
    oversize_dropped: u64,
}

impl<D: Datagram> Endpoint<D> {
    pub fn new(socket: D) -> Self {
        Self {
            socket,
            peers: BTreeMap::new(),
            received: VecDeque::new(),
            now: 0,
            stats: TransportStats::default(),
            max_message: DEFAULT_MAX_MESSAGE,
            oversize_dropped: 0,
        }
    }

    /// The largest reliable message a peer may send this endpoint. A longer one is dropped
    /// while it arrives (its fragments are still acknowledged, so the sender moves on), and
    /// counted in [`Endpoint::oversize_dropped`]. Without a limit a peer could make us buffer
    /// without bound.
    pub fn set_max_message(&mut self, bytes: usize) {
        self.max_message = bytes.max(FRAGMENT_PAYLOAD);
    }

    /// Reliable messages dropped for being over [`Endpoint::set_max_message`].
    pub fn oversize_dropped(&self) -> u64 {
        self.oversize_dropped
    }

    pub fn socket(&self) -> &D {
        &self.socket
    }

    pub fn socket_mut(&mut self) -> &mut D {
        &mut self.socket
    }

    /// When a datagram last arrived from `peer` (for time-outs).
    pub fn last_heard(&self, peer: PeerId) -> Option<Micros> {
        self.peers.get(&peer).and_then(|p| p.last_heard)
    }

    /// Reliable fragments sent but not acknowledged yet, plus those waiting for the window.
    pub fn pending_reliable(&self, peer: PeerId) -> usize {
        self.peers
            .get(&peer)
            .map(|p| p.unacked.len() + p.queued.len())
            .unwrap_or(0)
    }

    /// Makes room for one more peer when the table is full.
    fn make_room(&mut self) {
        if self.peers.len() < MAX_PEERS {
            return;
        }
        // One that was never sent anything reliable is in no session.
        let last = self
            .peers
            .iter()
            .min_by_key(|(_, p)| (p.next_seq != 0, p.alive.unwrap_or(Micros::MAX)))
            .map(|(id, _)| *id);
        if let Some(id) = last {
            self.peers.remove(&id);
        }
    }

    fn raw_send(&mut self, to: PeerId, bytes: &[u8]) {
        self.stats.bytes_sent += bytes.len() as u64;
        self.stats.datagrams_sent += 1;
        // A datagram that cannot leave is the same as a lost one; reliability resends.
        let _ = self.socket.send_to(to, bytes);
    }

    fn pump_window(&mut self, to: PeerId) {
        let now = self.now;
        let mut sends = Vec::new();
        if let Some(p) = self.peers.get_mut(&to) {
            while p.unacked.len() < WINDOW {
                let Some(d) = p.queued.pop_front() else { break };
                p.queued_bytes -= d.len();
                // Every queued datagram was built here, with its number in the header.
                let Some(seq) = d
                    .get(SEQ_AT..SEQ_AT + 4)
                    .and_then(|b| b.try_into().ok())
                    .map(u32::from_le_bytes)
                else {
                    continue;
                };
                p.unacked.insert(
                    seq,
                    Unacked {
                        datagram: d,
                        first_sent: now,
                        last_sent: now,
                        sends: 1,
                    },
                );
                sends.extend(p.leaving(seq));
            }
        }
        for d in sends {
            self.raw_send(to, &d);
        }
    }

    fn on_ack(&mut self, from: PeerId, stream: u32, next: u32, mask: u32) {
        let now = self.now;
        let Some(p) = self.peers.get_mut(&from).filter(|p| p.stream == stream) else {
            return; // of a stream that ended
        };
        let done: Vec<u32> = p
            .unacked
            .keys()
            .copied()
            .filter(|&s| {
                s.wrapping_sub(next) > u32::MAX / 2 // s < next (wrapping)
                    || {
                        let d = s.wrapping_sub(next);
                        (1..=32).contains(&d) && mask & (1 << (d - 1)) != 0
                    }
            })
            .collect();
        for s in done {
            if let Some(u) = p.unacked.remove(&s) {
                // Karn: only time fragments sent once.
                if u.sends == 1 {
                    let sample = now.saturating_sub(u.first_sent);
                    p.srtt = Some(match p.srtt {
                        Some(r) => (r * 7 + sample) / 8,
                        None => sample,
                    });
                }
            }
        }
        // Fast resend (decision 0815): a fragment the receiver still lacks while it has three
        // sent after it is lost, not late. It goes again at once, at most once a round trip,
        // instead of waiting for its time-out, which doubles with each loss; the fragments
        // behind it are held up meanwhile.
        let rtt = p.srtt.unwrap_or(RTO_START);
        let mut again = Vec::new();
        for (&s, u) in &mut p.unacked {
            let d = s.wrapping_sub(next);
            if d >= 32 {
                continue; // before `next` is acknowledged above; past the mask nothing is known
            }
            // Fragments the receiver has that come after this one.
            let after = (mask >> d).count_ones();
            if after >= 3 && now.saturating_sub(u.last_sent) >= rtt {
                u.last_sent = now;
                u.sends += 1;
                again.push(s);
            }
        }
        let out: Vec<Vec<u8>> = again.into_iter().filter_map(|s| p.leaving(s)).collect();
        self.stats.resends += out.len() as u64;
        for d in out {
            self.raw_send(from, &d);
        }
        self.pump_window(from);
    }

    fn on_fragment(
        &mut self,
        from: PeerId,
        [stream, base, seq]: [u32; 3],
        channel: u8,
        flags: u8,
        payload: &[u8],
    ) {
        let Some(p) = self.peers.get_mut(&from) else {
            return;
        };
        if !p.follow(stream, base) {
            return;
        }
        p.ack_owed = true;
        let ahead = seq.wrapping_sub(p.expected);
        if ahead > u32::MAX / 2 {
            return; // old duplicate; the ack above tells the sender again
        }
        if ahead as usize > 1024 {
            return; // far outside any window: hostile or broken, ignore
        }
        p.out_of_order
            .entry(seq)
            .or_insert((channel, flags, payload.to_vec()));
        let max = self.max_message;
        while let Some((channel, flags, data)) = p.out_of_order.remove(&p.expected) {
            p.expected = p.expected.wrapping_add(1);
            let last = flags & MORE == 0;
            if p.partial.is_empty() && flags & START == 0 {
                // The stream was picked up in the middle of a message.
                p.discarding = true;
            }
            if !p.discarding && p.partial.len() + data.len() > max {
                p.discarding = true;
                p.partial = Vec::new();
                self.oversize_dropped += 1;
            }
            if p.discarding {
                if last {
                    p.discarding = false;
                }
                continue;
            }
            p.partial.extend_from_slice(&data);
            if last {
                let data = std::mem::take(&mut p.partial);
                self.received.push_back(Packet {
                    from,
                    channel,
                    delivery: Delivery::Reliable,
                    data,
                });
            }
        }
    }

    fn handle(&mut self, from: PeerId, bytes: &[u8]) {
        self.stats.bytes_received += bytes.len() as u64;
        let now = self.now;
        if !self.peers.contains_key(&from) {
            self.make_room();
        }
        let p = self.peers.entry(from).or_insert_with(Peer::new);
        p.last_heard = Some(now);
        p.alive = Some(now);
        let mut r = Reader::new(bytes);
        match r.u8() {
            Some(UNRELIABLE) => {
                if let Some(channel) = r.u8() {
                    self.received.push_back(Packet {
                        from,
                        channel,
                        delivery: Delivery::Unreliable,
                        data: r.rest().to_vec(),
                    });
                }
            }
            Some(FRAGMENT) => {
                if let (Some(stream), Some(base), Some(seq), Some(ch), Some(flags)) =
                    (r.u32(), r.u32(), r.u32(), r.u8(), r.u8())
                {
                    let payload = r.rest();
                    self.on_fragment(from, [stream, base, seq], ch, flags, payload);
                }
            }
            Some(ACK) => {
                if let (Some(stream), Some(next), Some(mask)) = (r.u32(), r.u32(), r.u32()) {
                    self.on_ack(from, stream, next, mask);
                }
            }
            _ => {}
        }
    }
}

impl<D: Datagram> Transport for Endpoint<D> {
    fn local(&self) -> PeerId {
        self.socket.local()
    }

    fn send(&mut self, to: PeerId, delivery: Delivery, channel: u8, data: &[u8]) -> Result<(), NetError> {
        match delivery {
            Delivery::Unreliable => {
                if data.len() > MAX_UNRELIABLE {
                    return Err(NetError::new(
                        codes::TOO_LARGE,
                        format!(
                            "unreliable message of {} bytes; the limit is {MAX_UNRELIABLE}",
                            data.len()
                        ),
                    ));
                }
                let mut w = Writer::with(UNRELIABLE);
                w.u8(channel).raw(data);
                self.raw_send(to, &w.buf);
                Ok(())
            }
            Delivery::Reliable => {
                let p = self.peers.entry(to).or_insert_with(Peer::new);
                if p.queued_bytes + data.len() > MAX_QUEUED {
                    return Err(NetError::new(
                        codes::TOO_LARGE,
                        format!("more than {MAX_QUEUED} reliable bytes waiting for {to}"),
                    ));
                }
                let chunks: Vec<&[u8]> = if data.is_empty() {
                    vec![&[][..]]
                } else {
                    data.chunks(FRAGMENT_PAYLOAD).collect()
                };
                let last = chunks.len() - 1;
                for (i, c) in chunks.into_iter().enumerate() {
                    let seq = p.next_seq;
                    p.next_seq = p.next_seq.wrapping_add(1);
                    let start = if i == 0 { START } else { 0 };
                    let more = if i < last { MORE } else { 0 };
                    let mut w = Writer::with(FRAGMENT);
                    // The base is written when the fragment leaves.
                    w.u32(p.stream)
                        .u32(0)
                        .u32(seq)
                        .u8(channel)
                        .u8(start | more)
                        .raw(c);
                    p.queued_bytes += w.buf.len();
                    p.queued.push_back(w.buf);
                }
                self.pump_window(to);
                Ok(())
            }
        }
    }

    fn poll(&mut self, now: Micros) {
        self.now = now;
        self.socket.tick(now);
        for _ in 0..MAX_READS {
            let Some((from, bytes)) = self.socket.recv_from() else {
                break;
            };
            self.handle(from, &bytes);
        }
        self.peers
            .retain(|_, p| now.saturating_sub(*p.alive.get_or_insert(now)) < SILENT_FOR);
        // Resends and acks, peers in id order.
        let ids: Vec<PeerId> = self.peers.keys().copied().collect();
        for id in ids {
            let mut out = Vec::new();
            let Some(p) = self.peers.get_mut(&id) else {
                continue;
            };
            let rto = p.rto();
            let mut late = Vec::new();
            for (&seq, u) in &mut p.unacked {
                if late.len() >= MAX_RESENDS {
                    break;
                }
                let wait = rto.saturating_mul(1 << (u.sends - 1).min(4)).min(RTO_MAX);
                if now.saturating_sub(u.last_sent) >= wait {
                    u.last_sent = now;
                    u.sends += 1;
                    late.push(seq);
                }
            }
            out.extend(late.into_iter().filter_map(|seq| p.leaving(seq)));
            let resends = out.len() as u64;
            if p.ack_owed {
                p.ack_owed = false;
                let mut mask = 0u32;
                for i in 0..32u32 {
                    if p.out_of_order.contains_key(&p.expected.wrapping_add(1 + i)) {
                        mask |= 1 << i;
                    }
                }
                let mut w = Writer::with(ACK);
                w.u32(p.theirs.unwrap_or_default()).u32(p.expected).u32(mask);
                out.push(w.buf);
            }
            self.stats.resends += resends;
            for d in out {
                self.raw_send(id, &d);
            }
        }
    }

    fn receive(&mut self) -> Option<Packet> {
        self.received.pop_front()
    }

    fn forget(&mut self, peer: PeerId) {
        self.peers.remove(&peer);
    }

    fn restart(&mut self, peer: PeerId) {
        if let Some(p) = self.peers.get_mut(&peer) {
            p.restart();
        }
    }

    fn waiting(&self, peer: PeerId) -> usize {
        self.peers.get(&peer).map_or(0, |p| {
            p.queued_bytes + p.unacked.values().map(|u| u.datagram.len()).sum::<usize>()
        })
    }

    fn stats(&self) -> TransportStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loopback::{LinkConditions, LoopbackNet};

    #[test]
    fn reliable_survives_loss_reorder_and_duplicates() {
        let net = LoopbackNet::new(
            3,
            LinkConditions {
                latency_ms: 40.0,
                jitter_ms: 30.0,
                loss: 0.25,
                duplicate: 0.1,
            },
        );
        let mut a = Endpoint::new(net.endpoint());
        let mut b = Endpoint::new(net.endpoint());
        let big: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
        let msgs: Vec<Vec<u8>> = (0..40u8).map(|i| vec![i; i as usize]).collect();
        for m in &msgs {
            a.send(b.local(), Delivery::Reliable, 3, m).unwrap();
        }
        a.send(b.local(), Delivery::Reliable, 4, &big).unwrap();
        let mut got = Vec::new();
        for _ in 0..1000 {
            net.advance(10_000);
            let now = net.now();
            a.poll(now);
            b.poll(now);
            while let Some(p) = b.receive() {
                got.push(p);
            }
            if got.len() == msgs.len() + 1 {
                break;
            }
        }
        assert_eq!(got.len(), msgs.len() + 1, "everything arrives once");
        for (p, m) in got.iter().zip(&msgs) {
            assert_eq!(&p.data, m, "in order");
            assert_eq!(p.channel, 3);
        }
        assert_eq!(got.last().unwrap().data, big);
        assert!(a.stats().resends > 0);
        // Settle: every fragment is acknowledged in the end.
        for _ in 0..300 {
            net.advance(10_000);
            let now = net.now();
            a.poll(now);
            b.poll(now);
        }
        assert_eq!(a.pending_reliable(b.local()), 0);
    }

    #[test]
    fn oversize_reliable_is_dropped_and_the_next_arrives() {
        let net = LoopbackNet::new(5, LinkConditions::default());
        let mut a = Endpoint::new(net.endpoint());
        let mut b = Endpoint::new(net.endpoint());
        b.set_max_message(10_000);
        a.send(b.local(), Delivery::Reliable, 1, &vec![1; 50_000])
            .unwrap();
        a.send(b.local(), Delivery::Reliable, 1, &vec![2; 9_000]).unwrap();
        let mut got = Vec::new();
        for _ in 0..200 {
            net.advance(10_000);
            let now = net.now();
            a.poll(now);
            b.poll(now);
            while let Some(p) = b.receive() {
                got.push(p);
            }
        }
        assert_eq!(got.len(), 1, "only the message under the limit arrives");
        assert_eq!(got[0].data, vec![2; 9_000]);
        assert_eq!(b.oversize_dropped(), 1);
        assert_eq!(
            a.pending_reliable(b.local()),
            0,
            "the sender is not left resending"
        );
    }

    #[test]
    fn forget_drops_a_peers_queue() {
        let net = LoopbackNet::new(6, LinkConditions::default());
        let mut a = Endpoint::new(net.endpoint());
        let b = net.endpoint();
        a.send(b.local(), Delivery::Reliable, 1, &vec![0; 100_000])
            .unwrap();
        assert!(a.pending_reliable(b.local()) > 0);
        a.forget(b.local());
        assert_eq!(a.pending_reliable(b.local()), 0);
    }

    /// Polls both ends for `ms` milliseconds and returns what `b` got.
    fn run(
        net: &LoopbackNet,
        ends: &mut [&mut Endpoint<crate::loopback::LoopbackSocket>],
        ms: u64,
    ) -> Vec<Vec<u8>> {
        let mut got = Vec::new();
        for _ in 0..ms / 10 {
            net.advance(10_000);
            for e in ends.iter_mut() {
                e.poll(net.now());
            }
            if let Some(last) = ends.last_mut() {
                got.extend(std::iter::from_fn(|| last.receive()).map(|p| p.data));
            }
        }
        got
    }

    /// Decision 0775: one side forgets the other, in either direction and in the middle of a
    /// long message, and what is sent afterwards still arrives, once.
    #[test]
    fn messages_arrive_after_either_side_forgot_the_other() {
        let net = LoopbackNet::new(
            8,
            LinkConditions {
                latency_ms: 30.0,
                jitter_ms: 20.0,
                loss: 0.2,
                duplicate: 0.1,
            },
        );
        let mut a = Endpoint::new(net.endpoint());
        let mut b = Endpoint::new(net.endpoint());
        let to = b.local();
        for i in 0..5u8 {
            a.send(to, Delivery::Reliable, 1, &[i]).unwrap();
        }
        assert_eq!(run(&net, &mut [&mut a, &mut b], 3_000).len(), 5);
        b.forget(a.local());
        a.send(to, Delivery::Reliable, 1, b"receiver forgot").unwrap();
        assert_eq!(run(&net, &mut [&mut a, &mut b], 3_000), [b"receiver forgot"]);
        a.forget(to);
        a.send(to, Delivery::Reliable, 1, b"sender forgot").unwrap();
        assert_eq!(run(&net, &mut [&mut a, &mut b], 3_000), [b"sender forgot"]);
        // Half of this one is acknowledged when the receiver forgets: it is lost, no more.
        a.send(to, Delivery::Reliable, 1, &vec![7; 200_000]).unwrap();
        assert!(run(&net, &mut [&mut a, &mut b], 100).is_empty());
        b.forget(a.local());
        a.send(to, Delivery::Reliable, 1, b"after the cut").unwrap();
        assert_eq!(run(&net, &mut [&mut a, &mut b], 20_000), [b"after the cut"]);
        assert_eq!(a.pending_reliable(to), 0);
    }

    #[test]
    fn strangers_are_dropped_and_not_sent_to_for_ever() {
        let net = LoopbackNet::new(9, LinkConditions::default());
        let mut a = Endpoint::new(net.endpoint());
        a.poll(net.now());
        for i in 0..5_000u64 {
            a.handle(PeerId(1_000 + i), &[UNRELIABLE, 0]);
        }
        assert!(a.peers.len() <= MAX_PEERS, "{} peers kept", a.peers.len());
        // An answer to an address nobody is at.
        a.send(PeerId(9_999), Delivery::Reliable, 1, b"no").unwrap();
        for _ in 0..(SILENT_FOR / 1_000_000 + 1) {
            net.advance(1_000_000);
            a.poll(net.now());
        }
        let sent = a.stats().datagrams_sent;
        assert!(a.peers.is_empty(), "{} peers left", a.peers.len());
        for _ in 0..100 {
            net.advance(1_000_000);
            a.poll(net.now());
        }
        assert_eq!(a.stats().datagrams_sent, sent);
    }

    #[test]
    fn unreliable_size_limit() {
        let net = LoopbackNet::new(1, LinkConditions::default());
        let mut a = Endpoint::new(net.endpoint());
        let to = PeerId(2);
        let _b = net.endpoint();
        let e = a
            .send(to, Delivery::Unreliable, 0, &vec![0; MAX_UNRELIABLE + 1])
            .unwrap_err();
        assert_eq!(e.code, codes::TOO_LARGE);
        a.send(to, Delivery::Unreliable, 0, &vec![0; MAX_UNRELIABLE])
            .unwrap();
    }
}
