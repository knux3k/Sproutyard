# 0575: Desync reports name the first tick, component and field

Status: accepted

## Problem

A lockstep session (decision 0210) compares state hashes every `hash_interval` ticks. A failed
check says which slot and which tick, and nothing else: the person debugging has a hash and a
tick, and a desync is the hardest bug a deterministic engine has. NET-8 asks each peer to keep
enough to say where the states part, and an operation that names the first tick, entity,
component and field.

## Decision

- `engine_net::DesyncRecorder` (module `desync`), opt-in per peer: a checkpoint (an encoded
  snapshot and the live hash) where the session starts and at every hash tick, the newest
  `keep` of them (default 4), and the frames since the oldest (at most 2^18).
- On a desync at tick `T` the peer makes a `DesyncBundle`: the checkpoint before `T` (the last
  tick the peers agreed on), its live state at `T`, the frames between, and a hash per type at
  every tick in between. The per-tick hashes come from running those frames again from the
  checkpoint on the peer's own sim, which is then put back and checked by hash. The re-run is
  the peer's own code, so a build or platform difference shows at the tick it first acts, and
  the live sim pays nothing per tick beyond one snapshot per hash tick. A re-run that does not
  end on the live hash sets `replayed_same` false: the peer is not reproducible on its own
  (clock, threads, addresses), which is a finding in itself.
- Rows hash every component and resource type (`state_diff::type_hashes`, TLS-5), plus
  `<clock>` (the random generator) and `module:<name>` (a module's own saved state), so a
  difference that no component shows is still found.
- `desync::compare` of two peers' bundles of one desync: `first_tick` and `first_types` from the
  rows, `state_diff` at `T` with the differences of the first types listed first, the owning
  module of each type, and three checks: `same_start`, `same_inputs`, `replayed_same`.
- Protocol: a new reliable message `DESYNC` (kind 7) host to client carries the tick, and the
  client gets `SessionEvent::Desynced { tick }`. Additive: a client of an older build ignores a
  kind it does not know, so the session protocol keeps its version.
- File: one bundle per peer per desync, `SYDESYNC`, format 1, at most `MAX_BUNDLE` (64 MiB) on
  write and on read; the decoder never panics and reserves nothing by counts it read.
  `engine_agent::netplay::write_bundles` puts them in `<dir>/desync-<n>-t<tick>/slot-<s>.desync`
  and keeps the newest 8 folders (`engine_host::keep_newest`).
- Surfaces: `net_simulate` gains `desync_reports` and `desync_dir` (a read-only server refuses
  the folder, not the run); the new read-only operation `desync_compare` reads two files;
  `sproutyard netplay host|join --desync-dir` writes bundles over real sockets. One bundle per
  peer per run (its first desync) in `net_simulate`; the host writes one per desync tick, at
  most 8.

## Consequences

- Fields are listed at the failed tick `T`, not at `first_tick`: the other peer's state at
  `first_tick` exists only on that peer. The types at `first_tick` are exact; the fields at `T`
  are those types first, then what followed from them.
- Per-tick hashes cost one save and one scene parse per replayed tick, once per desync; the
  checkpoints cost one snapshot per hash tick while reports are on. Off by default.
- A replay with side effects (sounds, a game's own I/O in a system) runs those again; headless
  sessions and tests have none. A game turns reports on in test builds and play tests.
- `net_simulate` runs one build for every peer, so a report there points at something in the
  scene that is not a function of its inputs. Two builds or platforms need the real-socket
  path and two folders brought together; that has run on one machine only (OWN-6).
- The report fields are explained in the multiplayer skill's new page `desync.md` rather than
  in the operation schemas. `resources/list` stays under its limit of 12,500 (12,213 with the
  crowd page on main 9f72500). The tool listing limits go to 431,500 (all) and 225,000 (all
  lean): 430,955 and 224,250 measured with the crowd, weather and upgrade operations.
- `sproutyard netplay host` waited a fixed grace (time-out plus 10 s) after its last tick, so on
  a loaded runner it gave up on clients still well behind it and playing, and they reported
  "the host stopped answering" (the real-socket test's failures on 2026-12-09). The grace now
  counts from the last time the slowest client got further (`Host::slowest_needed`).
