# 0570: Connecting by join code through a relay the game maker runs

Date: 2026-12-14
Status: accepted

## Decision

- A new datagram backend, `engine_net::code_link::CodeLink` (cargo feature `join-code`),
  meets other players through a relay and is wrapped in `Endpoint` like UDP. Sessions above it
  (lockstep, rollback, hosted) do not change. The host opens a room and shows a 20-character
  join code (Crockford base32: 25 bits of room number, 75 bits of secret); others type it.
- The relay is a separate program, `sproutyard-relay` (crate `engine-relay`), that a game
  maker runs; the project runs no service. Its whole state is the plain struct `Relay`, which
  never reads the clock, socket or random source itself. The wire format is
  `engine_net::meet` (version byte, refusal codes `net.join.*`), with no crypto, so the relay
  needs none.
- The relay admits a joiner only with the room number and a 64-bit tag hashed from the secret,
  so guessing a room number gets nobody in, and a wrong number and a wrong tag are answered the
  same way. Members are numbered (host 0); `PeerId(member + 1)` above the link.
- Every member reaches every other one (the newer member starts each handshake), so star and
  mesh sessions both work. Each pair tries a direct path: sealed probes to the address the
  relay saw and the address the member reports for itself (the same home network), fast for
  5 s, then every 2 s. A probe answered on a direct address makes that the path; a direct path
  silent for 3.5 s falls back to the relay. Until then, and for routers that never allow it,
  the relay forwards.
- Bounds: rooms of at most 16; `--max-rooms` (10,000); members silent for 30 s are dropped
  (players keep alive every 5 s); a byte-rate bucket per member (256 KiB/s); one shared rate for
  new rooms and joins (200/s; a busy refusal makes a player wait and retry until 10 s). Tables
  are hash maps with fixed keys (the relay draws room numbers from its own seeded source) and
  shrink when mostly empty. `Relay::memory_bytes` counts them: about 230 bytes a room.
- Datagram sources may run timers: `Datagram::tick(now)` (default does nothing) is called by
  `Endpoint::poll` before reading. `Conditioned` passes it on.
- The one-process proof uses `engine_net::nat::NatNet`, a simulated internet with routers that
  map addresses either once per inside address (cone: a path can be punched) or once per
  destination (symmetric: relay only), both filtering replies by address and port.

## Why

Home routers block the typed-address path of NET-1 and not every game is on a store with its
own relay network. A relay the maker runs keeps the engine free of a service and of anyone's
account. Direct first keeps latency and the relay's bandwidth low; the relay keeps the worst
case working. A pure struct relay can be proved in one process with virtual time, as the area
rules ask.

## Consequences

- Default builds of `engine-net` gain nothing; `join-code` adds the crypto crates of
  decision 0571. The relay binary adds `ctrlc` and `getrandom`, both already in the lock file.
- Focuses: modularity (one more datagram backend, a separate program), tokens (one skill page),
  performance (no allocation per relayed datagram beyond the socket's own; direct path when
  possible), graphics (none).

## Rejected

- STUN/TURN/ICE: a full ICE agent is far more code and state than games need, and TURN needs
  credentials a small game does not have. The same two ideas (punch, else relay) in a small
  protocol of our own suffice.
- Port mapping requests to the router (UPnP, PCP): often off, and they open the player's
  router beyond the game's session.
- Relay-chosen codes: the relay would know the whole code. Here it knows the room number and a
  hash only.

## Not done yet

- `sproutyard serve` cannot register with a relay yet (its `relay` key is still refused): the
  pending part of NET-5.
- Real routers and two machines on different networks (owner check). IPv6 peers work through
  the relay; direct probes to IPv6 addresses are sent but not proved.
