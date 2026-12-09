# 0565: Two processes over real sockets, with a bad network on each socket

Status: accepted

## Problem

Co-op networking (decisions 0210 to 0213) had run only inside one process: `net_simulate` over
the in-process loopback on virtual time, and a few UDP tests on 127.0.0.1 in one process. A
real session differs in ways one process hides: separate address spaces and scene loads,
the operating system's sockets and timers, the real clock, a process that dies without a word.
NET-1 asks for that step on one machine, with injected trouble, in CI.

## Decision

- `engine_net::Conditioned<D>` (in `udp.rs`) wraps any `Datagram` and shapes what it sends with
  the existing `LinkConditions` (delay, jitter, loss, duplicates). The caller passes the time
  with `set_now` (the crate still reads no clock). Only the sending side is shaped, so a link
  between two shaped sockets gets the delay once per direction. Held datagrams are bounded
  (`MAX_HELD`, 4096); more count as lost.
- `sproutyard netplay host|join` runs one peer per process over `UdpDatagram`, wrapped in
  `Conditioned`, then `Endpoint`. Every peer plays seeded random input; each prints one JSON
  report with its state hash at the last tick. The host gathers `--wait-for` players before its
  first tick (`Host::pending_joins`, added for this), plays at `--tick-us` real microseconds per
  tick (faster than real time in tests), then waits until everyone left. `--vanish-at` makes a
  client stop talking without a goodbye. Frames go out after new ticks and once a tick while
  idle, not on every 1 ms wake-up.
- The proof is `netplay_e2e::two_processes_real_sockets_bad_network`: a host and two clients,
  150 ms delay, 20 ms jitter, 5% loss and 1% duplicates on every socket, ten minutes of game
  time (36,000 ticks at 1.5 ms), a third client joining by snapshot a third of the way in, the
  second client vanishing half way. It runs in every `cargo test` (Linux on pull requests,
  Windows on main). The nightly soak workflow runs it for an hour of game time on both
  systems (`SPROUTYARD_NETPLAY_MINUTES=60`) and a red result joins the nightly issue.
- A command, not an operation: an operation answers at once and opens no sockets; a peer that
  runs for minutes on the real clock is a process.

## Consequences

- What is left unchecked is two machines on different networks (OWN-6) and a store client.
- The starting players of a `netplay host` session join by snapshot at the first tick, like a
  late joiner; the start-list path (`Host::new` with clients) stays covered by `net_simulate`.
- The fast test spends about a minute of wall time; the debug sim costs about 0.5 ms a tick, so
  four processes on a four-core runner keep up at 1.5 ms a tick with room to spare. The host
  reports `slow_wakes` when it falls behind its clock.
