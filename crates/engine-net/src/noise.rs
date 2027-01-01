//! The encrypted session of a by-code connection (decision 0571): the Noise `NNpsk0`
//! handshake (X25519, ChaCha20-Poly1305, SHA-256) keyed by the secret half of the join code,
//! then datagrams sealed with an explicit counter and a replay window.
//!
//! Written from the Noise specification (revision 34) over audited primitives; the test
//! `noise_matches_snow` in `tests/join_code.rs` checks it byte for byte against the `snow`
//! crate. Nothing here reads the clock or the OS random source: ephemeral keys come from the
//! caller ([`crate::code_link::KeySource`]).
//!
//! For C readers: [`Initiator`] and [`Responder`] are plain structs on the caller's stack or
//! inside its peer table; they own the 32-byte keys by value. [`Session`] owns two expanded
//! cipher states (also by value, no heap). Sealing writes into a caller-owned `Vec<u8>`, so a
//! steady stream reuses one buffer.

use chacha20poly1305::aead::{AeadInOut, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use sha2::{Digest, Sha256};
use x25519_dalek::{PublicKey, StaticSecret};

/// The Noise protocol name; hashed into the first handshake state.
pub const PROTOCOL: &[u8] = b"Noise_NNpsk0_25519_ChaChaPoly_SHA256";
/// Bytes the AEAD tag adds.
pub const TAG: usize = 16;
/// First handshake message: an ephemeral key and an empty sealed payload.
pub const HELLO_LEN: usize = 32 + TAG;
/// Second handshake message: the same shape.
pub const WELCOME_LEN: usize = 32 + TAG;
/// How far back an out-of-order datagram is still accepted.
pub const REPLAY_WINDOW: u64 = 64;

/// Why a handshake message or a sealed datagram was refused. Callers count these and drop
/// the datagram; nothing is answered, so a forger learns nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// Wrong length for its kind.
    Shape,
    /// The tag did not verify: tampered, wrong key or wrong code.
    Tag,
    /// The counter was seen before or is older than the window.
    Replay,
    /// The peer's key is a low-order point (all-zero shared secret).
    WeakKey,
}

/// The rolling hash, chaining key and cipher key of a handshake (Noise `SymmetricState`).
struct Symmetric {
    h: [u8; 32],
    ck: [u8; 32],
    k: Option<[u8; 32]>,
    n: u64,
}

impl Symmetric {
    fn new(prologue: &[u8]) -> Self {
        // The name is longer than 32 bytes, so h starts as its hash (Noise 5.2).
        let h: [u8; 32] = Sha256::digest(PROTOCOL).into();
        let mut s = Self {
            h,
            ck: h,
            k: None,
            n: 0,
        };
        s.mix_hash(prologue);
        s
    }

    fn mix_hash(&mut self, data: &[u8]) {
        let mut d = Sha256::new();
        d.update(self.h);
        d.update(data);
        self.h = d.finalize().into();
    }

    /// Noise `HKDF(ck, ikm, n)` is RFC 5869 with salt `ck` and empty info; `out` takes n * 32.
    fn hkdf(ck: &[u8; 32], ikm: &[u8], out: &mut [u8]) {
        // Expanding at most 96 bytes from SHA-256 cannot fail (the limit is 255 * 32).
        let _ = Hkdf::<Sha256>::new(Some(ck), ikm).expand(&[], out);
    }

    fn mix_key(&mut self, ikm: &[u8]) {
        let mut out = [0u8; 64];
        Self::hkdf(&self.ck, ikm, &mut out);
        self.ck.copy_from_slice(&out[..32]);
        self.k = Some(half(&out, 1));
        self.n = 0;
    }

    fn mix_key_and_hash(&mut self, ikm: &[u8]) {
        let mut out = [0u8; 96];
        Self::hkdf(&self.ck, ikm, &mut out);
        self.ck.copy_from_slice(&out[..32]);
        self.mix_hash(&out[32..64]);
        self.k = Some(half(&out[32..], 1));
        self.n = 0;
    }

    /// Seals `plain` (empty in this protocol) with the handshake key and the hash as AD,
    /// appends it to `out`, and hashes the ciphertext.
    fn encrypt_and_hash(&mut self, plain: &[u8], out: &mut Vec<u8>) {
        let start = out.len();
        match self.k {
            Some(k) => {
                let h = self.h;
                seal_raw(&k, self.n, &h, plain, out);
                self.n += 1;
            }
            None => out.extend_from_slice(plain),
        }
        self.mix_hash(&out[start..]);
    }

    fn decrypt_and_hash(&mut self, sealed: &[u8]) -> Result<Vec<u8>, Refused> {
        let plain = match self.k {
            Some(k) => open_raw(&k, self.n, &self.h, sealed).ok_or(Refused::Tag)?,
            None => sealed.to_vec(),
        };
        if self.k.is_some() {
            self.n += 1;
        }
        self.mix_hash(sealed);
        Ok(plain)
    }

    /// Noise `Split`: the initiator's sending key first.
    fn split(&self) -> ([u8; 32], [u8; 32]) {
        let mut out = [0u8; 64];
        Self::hkdf(&self.ck, &[], &mut out);
        (half(&out, 0), half(&out, 1))
    }
}

fn half(bytes: &[u8], i: usize) -> [u8; 32] {
    let mut k = [0u8; 32];
    k.copy_from_slice(&bytes[i * 32..i * 32 + 32]);
    k
}

/// Noise nonce: four zero bytes, then the counter little-endian.
fn nonce(n: u64) -> Nonce {
    let mut b = [0u8; 12];
    b[4..].copy_from_slice(&n.to_le_bytes());
    Nonce::from(b)
}

fn seal_with(cipher: &ChaCha20Poly1305, n: u64, ad: &[u8], plain: &[u8], out: &mut Vec<u8>) {
    let start = out.len();
    out.extend_from_slice(plain);
    match cipher.encrypt_inout_detached(&nonce(n), ad, (&mut out[start..]).into()) {
        Ok(tag) => out.extend_from_slice(&tag),
        // Only messages over 256 GiB fail; ours are under 2 KiB. Never send plain text.
        Err(_) => out.truncate(start),
    }
}

fn open_with(cipher: &ChaCha20Poly1305, n: u64, ad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    let body = sealed.len().checked_sub(TAG)?;
    let mut buf = sealed[..body].to_vec();
    let tag = chacha20poly1305::Tag::try_from(&sealed[body..]).ok()?;
    cipher
        .decrypt_inout_detached(&nonce(n), ad, (&mut buf[..]).into(), &tag)
        .ok()?;
    Some(buf)
}

fn seal_raw(k: &[u8; 32], n: u64, ad: &[u8], plain: &[u8], out: &mut Vec<u8>) {
    seal_with(&ChaCha20Poly1305::new(&Key::from(*k)), n, ad, plain, out);
}

fn open_raw(k: &[u8; 32], n: u64, ad: &[u8], sealed: &[u8]) -> Option<Vec<u8>> {
    open_with(&ChaCha20Poly1305::new(&Key::from(*k)), n, ad, sealed)
}

fn dh(secret: &StaticSecret, public: &[u8; 32]) -> Result<[u8; 32], Refused> {
    let shared = secret.diffie_hellman(&PublicKey::from(*public));
    if !shared.was_contributory() {
        return Err(Refused::WeakKey);
    }
    Ok(shared.to_bytes())
}

/// The side that sends the first message (the player who joins).
pub struct Initiator {
    sym: Symmetric,
    e: StaticSecret,
}

impl Initiator {
    /// `psk` is derived from the join code; `ephemeral` must be fresh random bytes;
    /// `prologue` binds the handshake to its room and members (both sides pass the same).
    /// Returns the state and the first message ([`HELLO_LEN`] bytes).
    pub fn start(psk: &[u8; 32], ephemeral: [u8; 32], prologue: &[u8]) -> (Self, Vec<u8>) {
        let mut sym = Symmetric::new(prologue);
        sym.mix_key_and_hash(psk);
        let e = StaticSecret::from(ephemeral);
        let e_pub = PublicKey::from(&e).to_bytes();
        let mut msg = Vec::with_capacity(HELLO_LEN);
        msg.extend_from_slice(&e_pub);
        sym.mix_hash(&e_pub);
        sym.mix_key(&e_pub);
        sym.encrypt_and_hash(&[], &mut msg);
        (Self { sym, e }, msg)
    }

    /// Reads the second message and gives the session.
    pub fn finish(mut self, welcome: &[u8]) -> Result<Session, Refused> {
        if welcome.len() != WELCOME_LEN {
            return Err(Refused::Shape);
        }
        let re = half(welcome, 0);
        self.sym.mix_hash(&re);
        self.sym.mix_key(&re);
        let shared = dh(&self.e, &re)?;
        self.sym.mix_key(&shared);
        self.sym.decrypt_and_hash(&welcome[32..])?;
        let (send, recv) = self.sym.split();
        Ok(Session::new(send, recv))
    }
}

/// The side that answers (the player already in the room).
pub struct Responder;

impl Responder {
    /// Reads the first message and answers it: the session and the second message
    /// ([`WELCOME_LEN`] bytes). A wrong code fails here with [`Refused::Tag`].
    pub fn answer(
        psk: &[u8; 32],
        ephemeral: [u8; 32],
        prologue: &[u8],
        hello: &[u8],
    ) -> Result<(Session, Vec<u8>), Refused> {
        if hello.len() != HELLO_LEN {
            return Err(Refused::Shape);
        }
        let mut sym = Symmetric::new(prologue);
        sym.mix_key_and_hash(psk);
        let re = half(hello, 0);
        sym.mix_hash(&re);
        sym.mix_key(&re);
        sym.decrypt_and_hash(&hello[32..])?;
        let e = StaticSecret::from(ephemeral);
        let e_pub = PublicKey::from(&e).to_bytes();
        let mut msg = Vec::with_capacity(WELCOME_LEN);
        msg.extend_from_slice(&e_pub);
        sym.mix_hash(&e_pub);
        sym.mix_key(&e_pub);
        let shared = dh(&e, &re)?;
        sym.mix_key(&shared);
        sym.encrypt_and_hash(&[], &mut msg);
        let (to_responder, to_initiator) = sym.split();
        Ok((Session::new(to_initiator, to_responder), msg))
    }
}

/// An established session: seals outgoing datagrams with a counter, opens incoming ones once
/// each. Over unreliable datagrams the counter travels in the clear (it is the AEAD nonce and
/// is authenticated), and a 64-wide window drops replays while allowing reordering.
pub struct Session {
    send: ChaCha20Poly1305,
    recv: ChaCha20Poly1305,
    next: u64,
    /// Highest counter accepted plus one (0: none yet).
    top: u64,
    /// Bit i set: counter `top - 1 - i` was accepted.
    seen: u64,
    refused: u64,
}

impl Session {
    fn new(send: [u8; 32], recv: [u8; 32]) -> Self {
        Self {
            send: ChaCha20Poly1305::new(&Key::from(send)),
            recv: ChaCha20Poly1305::new(&Key::from(recv)),
            next: 0,
            top: 0,
            seen: 0,
            refused: 0,
        }
    }

    /// Appends the counter (8 bytes) and the sealed `plain` to `out`. `ad` is authenticated,
    /// not encrypted (the clear header in front of it).
    pub fn seal(&mut self, ad: &[u8], plain: &[u8], out: &mut Vec<u8>) {
        let n = self.next;
        // 2^64 datagrams never happen; stopping at the top keeps a nonce from repeating.
        self.next = self.next.saturating_add(1);
        out.extend_from_slice(&n.to_le_bytes());
        seal_with(&self.send, n, ad, plain, out);
    }

    /// Opens `sealed` (counter then ciphertext). Tampered, forged and replayed datagrams are
    /// refused and counted in [`Session::refused`].
    pub fn open(&mut self, ad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, Refused> {
        let r = self.open_inner(ad, sealed);
        if r.is_err() {
            self.refused += 1;
        }
        r
    }

    fn open_inner(&mut self, ad: &[u8], sealed: &[u8]) -> Result<Vec<u8>, Refused> {
        if sealed.len() < 8 + TAG {
            return Err(Refused::Shape);
        }
        let mut c = [0u8; 8];
        c.copy_from_slice(&sealed[..8]);
        let n = u64::from_le_bytes(c);
        // Cheap replay check before the cipher; the window moves only after the tag checks.
        if n < self.top && (self.top - 1 - n >= REPLAY_WINDOW || self.seen >> (self.top - 1 - n) & 1 == 1) {
            return Err(Refused::Replay);
        }
        let plain = open_with(&self.recv, n, ad, &sealed[8..]).ok_or(Refused::Tag)?;
        if n >= self.top {
            let shift = n + 1 - self.top;
            self.seen = if shift >= 64 { 0 } else { self.seen << shift };
            self.seen |= 1;
            self.top = n + 1;
        } else {
            self.seen |= 1 << (self.top - 1 - n);
        }
        Ok(plain)
    }

    /// Datagrams refused since the session started.
    pub fn refused(&self) -> u64 {
        self.refused
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(psk_a: [u8; 32], psk_b: [u8; 32]) -> Result<(Session, Session), Refused> {
        let (i, hello) = Initiator::start(&psk_a, [1; 32], b"room");
        let (r, welcome) = Responder::answer(&psk_b, [2; 32], b"room", &hello)?;
        Ok((i.finish(&welcome)?, r))
    }

    #[test]
    fn sessions_talk_both_ways() {
        let (mut a, mut b) = pair([7; 32], [7; 32]).unwrap();
        let mut out = Vec::new();
        a.seal(b"hdr", b"hello", &mut out);
        assert_eq!(b.open(b"hdr", &out).unwrap(), b"hello");
        out.clear();
        b.seal(b"", b"back", &mut out);
        assert_eq!(a.open(b"", &out).unwrap(), b"back");
    }

    #[test]
    fn wrong_code_fails_the_handshake() {
        assert_eq!(pair([7; 32], [8; 32]).err(), Some(Refused::Tag));
    }

    #[test]
    fn tamper_replay_and_reorder() {
        let (mut a, mut b) = pair([7; 32], [7; 32]).unwrap();
        let mut msgs = Vec::new();
        for i in 0..80u8 {
            let mut out = Vec::new();
            a.seal(b"h", &[i], &mut out);
            msgs.push(out);
        }
        // Tampered body, header and counter are all refused.
        let mut bad = msgs[0].clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert_eq!(b.open(b"h", &bad), Err(Refused::Tag));
        assert_eq!(b.open(b"x", &msgs[0]), Err(Refused::Tag));
        assert_eq!(b.open(b"h", &msgs[70]).unwrap(), vec![70]);
        // Reordered inside the window: fine once; again: a replay.
        assert_eq!(b.open(b"h", &msgs[10]).unwrap(), vec![10]);
        assert_eq!(b.open(b"h", &msgs[10]), Err(Refused::Replay));
        // Older than the window.
        assert_eq!(b.open(b"h", &msgs[5]), Err(Refused::Replay));
        assert_eq!(b.open(b"h", &msgs[79]).unwrap(), vec![79]);
        assert_eq!(b.refused(), 4);
        assert_eq!(b.open(b"h", &msgs[0][..10]), Err(Refused::Shape));
    }

    #[test]
    fn low_order_key_is_refused() {
        let (i, _) = Initiator::start(&[7; 32], [1; 32], b"");
        // The all-zero point gives an all-zero secret. Seal a matching tag is impossible, but
        // the weak-key check comes first.
        let mut welcome = vec![0u8; WELCOME_LEN];
        welcome[32] = 1;
        assert_eq!(i.finish(&welcome).err(), Some(Refused::WeakKey));
    }

    /// The window against the plain rule: a counter is taken once, and only while it is
    /// under `REPLAY_WINDOW` behind the highest one taken.
    #[test]
    fn the_replay_window_takes_each_counter_once_while_it_is_recent() {
        let (mut a, mut b) = pair([7; 32], [7; 32]).unwrap();
        let msgs: Vec<Vec<u8>> = (0..400)
            .map(|_| {
                let mut out = Vec::new();
                // Nothing inside: the shortest datagram there is.
                a.seal(b"h", &[], &mut out);
                out
            })
            .collect();
        let mut taken: Vec<u64> = Vec::new();
        let mut open = |n: u64| {
            let fresh = !taken.contains(&n) && taken.iter().all(|&t| t < n + REPLAY_WINDOW);
            let got = b.open(b"h", &msgs[n as usize]);
            assert_eq!(got.is_ok(), fresh, "counter {n} after {taken:?}");
            if fresh {
                taken.push(n);
            }
        };
        // Out of order and twice over, then the two sides of the window's edge.
        for n in [
            0, 2, 1, 2, 0, 1, 5, 3, 5, 3, 4, 80, 17, 16, 17, 16, 79, 81, 18, 17,
        ] {
            open(n);
        }
        // A jump of exactly the window, of more than it, and a walk that mixes old and new.
        for n in [145, 81, 82, 300, 145, 236, 237, 300] {
            open(n);
        }
        for i in 0..600u64 {
            open(300 + (i * 37) % 97);
        }
    }

    /// The counter is the nonce: with one nonce for all, the same bytes would seal the same
    /// way, and a datagram sent again under another counter would open.
    #[test]
    fn the_counter_is_the_nonce() {
        let (mut a, mut b) = pair([7; 32], [7; 32]).unwrap();
        let (mut first, mut second) = (Vec::new(), Vec::new());
        a.seal(b"h", b"same", &mut first);
        a.seal(b"h", b"same", &mut second);
        assert_ne!(first[8..], second[8..]);
        first[0] = 9;
        assert_eq!(b.open(b"h", &first), Err(Refused::Tag));
    }
}
