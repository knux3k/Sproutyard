# 0571: Encrypting by-code sessions: Noise NNpsk0 over audited primitives

Date: 2026-12-14
Status: accepted

## Decision

- Each pair of members runs the Noise handshake `Noise_NNpsk0_25519_ChaChaPoly_SHA256`, the
  pre-shared key being SHA-256 of the join code's 75-bit secret. The prologue binds the room
  number and both member numbers. Two messages of 48 bytes each; a wrong code fails the first
  one (`Refused::Tag`), and a low-order key is refused before use.
- After it, each datagram is sealed with ChaCha20-Poly1305 under the split keys. The 64-bit
  counter travels in the clear and is the nonce; the 8-byte clear header (kind, version, room,
  from, to) is the associated data. A 64-wide window accepts reordering and refuses replays,
  moving only after the tag checks. Refused datagrams are dropped silently and counted.
- `engine_net::noise` is written from the Noise specification over RustCrypto's
  `chacha20poly1305`, `hkdf` and `sha2` and dalek's `x25519-dalek`, all pure Rust, default
  features off. `noise_matches_snow` checks both roles byte for byte against the `snow` crate
  (a test-only dependency).
- Keys come from `KeySource`: SHA-256 of a 32-byte seed and a counter; games seed it from the
  OS (`KeySource::from_os`), tests from a constant. The relay's tokens and room numbers come
  from its own seeded source the same way.

## Why

The package asks for sessions encrypted and authenticated with an audited safe-Rust library.
The primitive crates are the audited part (ChaCha20-Poly1305 by NCC Group, 2020;
curve25519-dalek by Quarkslab, 2019; their current releases are maintained successors of the
audited code); `snow` has had no formal audit, so it checks our code instead of carrying it.
NNpsk0 needs no long-term keys, which players do not have: knowing the code is the
authentication, for both sides.

## Consequences

- Against eavesdroppers and anyone without the code: contents are secret and unforgeable,
  a stranger cannot take a seat in the handshake. The relay, which sees the first handshake
  message, could try secrets offline: 2^75 attempts, beyond any practical budget for a game
  session. A shorter code would trade that margin away; a password-authenticated exchange
  would remove it but has no audited Rust library.
- The crates contain `unsafe` for SIMD backends (chacha20, curve25519-dalek); our code adds
  none. Licences: MIT OR Apache-2.0, BSD-3-Clause (dalek, subtle); all on the allow list.
  Build cost: about 20 small crates, only with `join-code`.
- Focuses: modularity (behind a feature), tokens (one page), performance (one AEAD per
  datagram, no allocation beyond the packet), graphics (none).

## Rejected

- `snow` as the implementation: unaudited and more general than needed.
- DTLS or QUIC (`rustls` with `ring`): certificates players do not have, and `ring` carries C
  and assembly.
- `spake2` (a real password-authenticated exchange): not audited; the long code makes the
  offline attack impractical without it.
