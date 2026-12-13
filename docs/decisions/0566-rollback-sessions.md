# 0566: Rollback sessions: run local input at once, guess and correct the rest

Status: accepted

## Problem

Lockstep (decision 0210) runs a tick only when the host has stamped every player's input for
it, so every player feels the round trip to the host. Fighting, sports and fast platform games
need a press to act on the next frame. Roadmap package NET-2 asks for a session mode that runs
the local input at once, guesses remote input, keeps snapshots and restores and runs again on a
wrong guess, with input delay and a largest rollback as settings, and `net_simulate` support.

## Decision

- `engine_net::RollbackSession` (`rollback.rs`) is a new session beside lockstep, knowing
  nothing of the simulation. Each fixed step: `poll`, `set_local`, `advance` (returns a `Step`:
  an optional tick to roll back to, then the tick to run or none), `flush`. `frame(tick)` gives
  the inputs of a tick as lockstep `Frame`s, so `apply_frame`, per-player actions
  `p<slot>.<action>` and `NetPlayers` work unchanged; the first tick's frame brings every
  player in.
- Inputs travel as changes per tick, as in lockstep. The guess is therefore "no change": every
  remote action keeps its last known value, which is the usual "repeat the last input". A
  guess was wrong exactly when an input for a tick already run holds a change; the session
  keeps the earliest such tick and the next `advance` returns it.
- Peer to peer with a fixed roster: every player sends its own input to every other player
  (no host stamps anything, so no player waits for a third). Each `INPUTS` packet carries every
  tick the receiver has not acknowledged (one lost packet costs nothing), the sender's tick,
  and its view of how far it is ahead of the receiver. Joins, drops, watchers and host
  migration stay lockstep features; a player silent past `timeout_us` is `PeerLost` and no
  tick after its last input can be confirmed, so the game ends or pauses the match.
- `confirmed()`: ticks below it have every player's input and are final on every peer. State
  hashes are taken only there (every `hash_interval` ticks, from the snapshot of that tick or
  the sim) and compared between every pair of players over the reliable channel
  (`RollbackEvent::Desync`).
- Settings: `input_delay` (0 to 15 ticks; 0 runs a press on the next tick), `max_rollback`
  (1 to 60, default 12 = 200 ms: how far a player may run past the confirmed tick before it
  waits, and so the deepest rollback and the number of snapshots kept).
- Time sync: half the difference between my view of the gap to a player and its view of the
  gap to me is how far ahead I really am, whatever the latency. On average more than one tick
  ahead (at least 10 samples), a player skips one step, at most one in 20 ticks.
- Messages start with a kind and `rollback::VERSION`; another version is reported once
  (`Refused`) and the peer ignored. Decoders are bounded (changes per tick, hash length, packet
  size) and return on bad bytes.
- `net_simulate` gains `mode` (`lockstep` default, `rollback`), `input_delay` and
  `max_rollback`, and reports `rollback`: rollbacks per second and re-run ticks per second per
  player, mean and deepest depth, stalls, time-sync waits and module-state warnings
  (decision 0567). Re-run cost is given in ticks: the crate reads no clock, so time per tick is
  measured where it is timed (the release budgets of decision 0567).

## Consequences

- Measured on the drift scene (cloud container, debug): two players at 120 ms each way, 10 ms
  jitter and 2% loss confirm 36,000 ticks (ten minutes) with every hash equal, about 6
  rollbacks a second per player, mean depth 8 ticks, deepest 9, no stalls.
- The duel example (`examples/duel.scene.json`, decision 0568) shows it with scripts.
- Traffic grows with the square of the players; 8 is the limit.
- What is not here: joining a running rollback match, spectators of one (lockstep has both),
  a player's own input lag shown to the player, and real sockets between machines (NET-1's
  harness runs lockstep only).

The rollback page's `resources/list` entry took the whole listing to 16,133 bytes against the
16,000 ceiling of decision 0725, with the newest main already at 15,978. The ceiling rises to
17,000: one more page entry is about 140 bytes, and folding the page into the skill body would
push that body past its 4,000-byte limit. Per-skill budgets still pin each skill's share.
