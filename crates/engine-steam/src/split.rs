//! Large reliable messages over Steam: cut into parts, held back while Steam's send buffer is
//! full, and put together again (decision 0775). No Steam calls here, so it is tested without
//! a client.
//!
//! Every message carries one leading byte: [`MORE`] on every part but the last, [`RELIABLE`],
//! and [`START`] on the first part.

use engine_net::{Delivery, NetError, PeerId, codes};
use std::collections::{BTreeMap, VecDeque};

const MORE: u8 = 1;
const RELIABLE: u8 = 2;
const START: u8 = 4;
/// Bytes of one part. Steam refuses a message that would take what waits for one peer past
/// 512 KiB (its default send buffer), so parts are well below that.
const PART: usize = 128 << 10;
/// Reliable bytes held back per peer before a send is refused, and the largest message put
/// together: the same bounds as [`engine_net::Endpoint`].
const MAX_BYTES: usize = 64 << 20;

/// What Steam did with one part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Sent {
    Yes,
    /// Its buffer for this peer is full: try again later.
    Full,
    Failed(i32),
}

/// `data` as the messages that carry it.
pub(crate) fn parts(delivery: Delivery, data: &[u8]) -> Vec<Vec<u8>> {
    if delivery == Delivery::Unreliable {
        return vec![with_head(START, data)];
    }
    let count = data.len().div_ceil(PART).max(1);
    (0..count)
        .map(|i| {
            let part = data.chunks(PART).nth(i).unwrap_or_default();
            let start = if i == 0 { START } else { 0 };
            let more = if i + 1 < count { MORE } else { 0 };
            with_head(RELIABLE | start | more, part)
        })
        .collect()
}

fn with_head(head: u8, body: &[u8]) -> Vec<u8> {
    let mut m = Vec::with_capacity(body.len() + 1);
    m.push(head);
    m.extend_from_slice(body);
    m
}

#[derive(Default)]
struct Waiting {
    parts: VecDeque<(u8, Vec<u8>)>,
    bytes: usize,
}

/// Reliable parts per peer that Steam had no room for yet, in order.
#[derive(Default)]
pub(crate) struct Outgoing(BTreeMap<PeerId, Waiting>);

impl Outgoing {
    /// Sends the parts of a message through `send`, or keeps them for [`Outgoing::pump`].
    pub fn push(
        &mut self,
        to: PeerId,
        channel: u8,
        parts: Vec<Vec<u8>>,
        send: &mut dyn FnMut(u8, &[u8]) -> Sent,
    ) -> Result<(), NetError> {
        let w = self.0.entry(to).or_default();
        let more: usize = parts.iter().map(Vec::len).sum();
        if w.bytes + more > MAX_BYTES {
            return Err(NetError::new(
                codes::TOO_LARGE,
                format!("more than {MAX_BYTES} reliable bytes waiting for {to}"),
            ));
        }
        w.bytes += more;
        w.parts.extend(parts.into_iter().map(|p| (channel, p)));
        self.pump(to, send)
    }

    /// Sends what waits for `to` until Steam is full again. After a failure nothing is kept:
    /// the connection is gone, and half a message is of no use.
    pub fn pump(&mut self, to: PeerId, send: &mut dyn FnMut(u8, &[u8]) -> Sent) -> Result<(), NetError> {
        let Some(w) = self.0.get_mut(&to) else {
            return Ok(());
        };
        while let Some((channel, part)) = w.parts.front() {
            match send(*channel, part) {
                Sent::Yes => {
                    w.bytes -= part.len();
                    w.parts.pop_front();
                }
                Sent::Full => return Ok(()),
                Sent::Failed(code) => {
                    self.0.remove(&to);
                    return Err(NetError::new(
                        codes::IO,
                        format!("SendMessageToUser to {to} returned {code}"),
                    ));
                }
            }
        }
        self.0.remove(&to);
        Ok(())
    }

    pub fn peers(&self) -> Vec<PeerId> {
        self.0.keys().copied().collect()
    }

    pub fn forget(&mut self, peer: PeerId) {
        self.0.remove(&peer);
    }
}

/// Messages being put together, per peer and channel.
#[derive(Default)]
pub(crate) struct Incoming(BTreeMap<(PeerId, u8), Vec<u8>>);

impl Incoming {
    /// Takes one message from Steam; returns a whole one when `message` completes it.
    pub fn take(&mut self, from: PeerId, channel: u8, message: &[u8]) -> Option<(Delivery, Vec<u8>)> {
        let (&head, body) = message.split_first()?;
        if head & RELIABLE == 0 {
            return Some((Delivery::Unreliable, body.to_vec()));
        }
        let key = (from, channel);
        if head & START != 0 {
            self.0.insert(key, Vec::new());
        }
        // A part whose start never came, or was too long already, is dropped.
        let buf = self.0.get_mut(&key)?;
        if buf.len() + body.len() > MAX_BYTES {
            self.0.remove(&key);
            return None;
        }
        buf.extend_from_slice(body);
        if head & MORE != 0 {
            return None;
        }
        self.0.remove(&key).map(|whole| (Delivery::Reliable, whole))
    }

    pub fn forget(&mut self, peer: PeerId) {
        self.0.retain(|(p, _), _| *p != peer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: PeerId = PeerId(1);

    /// Steam's send buffer as its networking library keeps it: a message that would take the
    /// waiting bytes past 512 KiB is refused whole.
    #[derive(Default)]
    struct Pipe {
        waiting: Vec<(u8, Vec<u8>)>,
    }

    impl Pipe {
        fn send(&mut self, channel: u8, m: &[u8]) -> Sent {
            let bytes: usize = self.waiting.iter().map(|(_, m)| m.len()).sum();
            if bytes + m.len() > 512 << 10 {
                return Sent::Full;
            }
            self.waiting.push((channel, m.to_vec()));
            Sent::Yes
        }
    }

    #[test]
    fn a_message_larger_than_the_send_buffer_arrives_and_so_does_the_next() {
        let (mut out, mut into, mut pipe) = (Outgoing::default(), Incoming::default(), Pipe::default());
        let big: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
        for m in [&big[..], b"next", b""] {
            out.push(A, 1, parts(Delivery::Reliable, m), &mut |c, m| pipe.send(c, m))
                .unwrap();
        }
        let mut got = Vec::new();
        for _ in 0..20 {
            for (channel, m) in pipe.waiting.drain(..) {
                got.extend(into.take(A, channel, &m));
                // One that may be lost arrives in between and is not mixed in.
                let loose = parts(Delivery::Unreliable, b"loose");
                assert_eq!(
                    into.take(A, channel, &loose[0]),
                    Some((Delivery::Unreliable, b"loose".to_vec()))
                );
            }
            out.pump(A, &mut |c, m| pipe.send(c, m)).unwrap();
        }
        let got: Vec<Vec<u8>> = got.into_iter().map(|(_, m)| m).collect();
        assert!(
            got == [big, b"next".to_vec(), Vec::new()],
            "{} messages",
            got.len()
        );
        assert!(out.peers().is_empty() && into.0.is_empty());
    }

    #[test]
    fn half_a_message_does_not_reach_the_next_one() {
        let mut into = Incoming::default();
        let cut = parts(Delivery::Reliable, &vec![1; PART * 2]);
        assert_eq!(into.take(A, 1, &cut[0]), None);
        let next = parts(Delivery::Reliable, b"next");
        assert_eq!(
            into.take(A, 1, &next[0]),
            Some((Delivery::Reliable, b"next".to_vec()))
        );
        assert_eq!(into.take(A, 1, &cut[1]), None, "an end without its start");
    }

    #[test]
    fn a_failed_send_is_told_and_keeps_nothing() {
        let mut out = Outgoing::default();
        let e = out.push(A, 1, parts(Delivery::Reliable, b"x"), &mut |_, _| Sent::Failed(3));
        assert_eq!(e.unwrap_err().code, codes::IO);
        assert!(out.peers().is_empty());
    }
}
