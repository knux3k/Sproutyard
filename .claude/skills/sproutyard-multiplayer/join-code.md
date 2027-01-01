# Join codes through a relay, no store (decisions 0570, 0571)

Players far apart, behind home routers, on a game sold outside any store: the host gets a
code like `7KQ2M-X9TPA-4HDNR-B0WEZ`, the others type it.

## Run a relay

The game maker runs `sproutyard-relay` on any machine with a public address (the engine
project runs none). It prints one JSON line when listening, a status line every
`--status-every-s` seconds and a last one on Ctrl-C or SIGTERM. Limits: `--max-rooms`
(10,000), `--idle-s` (30), `--kib-per-s` per member (256), `--joins-per-s` (200). Memory:
about 230 bytes a room; 1,000 idle rooms stay under 320 KiB of tables.

## From the command line (decision 0818)

`serve` with `"relay": "<host:port>"`, or `netplay host <scene> --relay <host:port>`, prints the
code; `netplay join <scene> --relay <host:port> --code <code>` joins. Reports and status lines
say under `room` how many players are `direct` and how many `through_relay`.

## In the game's Rust code (cargo feature `join-code` of engine-net)

- Host: `engine_net::code_link::CodeLink::host(socket, relay, max_players, KeySource::from_os()?)`;
  tick it until `state()` is `LinkState::Ready`, then show `code()`.
- Others: `CodeLink::join(socket, relay, JoinCode::parse(typed)?, KeySource::from_os()?)`.
  `JoinCode::parse` forgives lower case, dashes, spaces, I/L for 1 and O for 0.
- The socket is any datagram source (`UdpDatagram::bind`). Wrap the link in `Endpoint::new` once
  it is ready and run lockstep, rollback or hosted sessions on it as usual: the host is
  `PeerId(1)`, the others 2, 3 and on. Every member reaches every other one.
- `path(peer)`: `Path::Direct` when both routers let a direct path through (found within a
  second or two), `Path::Relay` otherwise (some routers never allow it), `Path::Handshake`
  while keys are agreed. Switching is automatic, both ways.
- Failures are `LinkState::Failed` with a stable code: `net.join.no_room` (wrong or old code),
  `net.join.full`, `net.join.version`, `net.join.unreachable` (no relay answer in 10 s),
  `net.join.closed` (the host left).
- A relay that restarts forgets its rooms. The host's link opens another by itself: show
  `code()` again when it changes (there is none in between). Direct players play on; those who went
  through the relay see `net.join.no_room` and join with the new code.

## Safety

Each pair of players agrees keys with the Noise handshake keyed by the code's secret half;
every datagram is sealed (ChaCha20-Poly1305) and counted. A changed, forged or replayed
datagram is dropped and counted in `stats().refused`. The relay sees room numbers, addresses
and sizes, never contents; it cannot join without the code. Treat a code like a password
for that session.

## Test without a network

`engine_net::nat::NatNet` simulates the internet with routers: `NatKind::Cone` (a direct path
can be punched) and `NatKind::Symmetric` (relay only); `NatNet::tamper_next` and `NatNet::replay_last` attack
a socket. Drive `engine_relay::Relay` with the same virtual time.
