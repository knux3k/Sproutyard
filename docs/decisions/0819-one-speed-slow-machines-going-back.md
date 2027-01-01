# 0819: One speed for everyone, slow machines, going back together

Date: 2027-01-01. Status: accepted. Package NET-23 (`roadmap/network-3.md`). On decisions
0210, 0340, 0357, 0576, 0577, 0811, 0813 and 0815.

## Problem

`TimeControl` is state, so a speed changed in a session changes on every peer at one tick, but
the host loops of `netplay` and `serve` made a tick every `tick_us` whatever it said. A client
too slow for the session fell behind without a word to the game and was dropped 65,536 ticks
(18 minutes) later. Nothing took a session back to an earlier tick.

## Decision

Speed. `HostPace` (`pace.rs`) says when the host's next tick is due: `tick_us` divided by the
speed the world asks. Only the host reads it; clients run what arrives, so nothing travels. A
turn of the loop ends after 8 ms at a speed above 1 (the share of 0357) or after 64 ticks, and
what a slow host missed is let go: the session runs slower than asked, never in a burst.

Slow machines. Every input packet says how long the sender's ticks took; the next tick it has
to run was there already.

- A player is behind when the frame `behind_ticks` (45) past its next one was made longer ago
  than a round trip and 40 ms. Frames on their way do not count, so neither distance nor 8x
  speed makes a player slow. Back in step at half of that.
- `SessionEvent::Behind { slot, ticks }` and `Caught { slot }` on the host, and on the client
  about itself. `Host::lag(slot)` gives the numbers at any time.
- `max_lag_ticks` (1,800, half a minute at normal speed) drops a player, who is told
  `TOO_FAR_BEHIND`. It counts from the client's best since its welcome, so one that joined a
  big world and has much to run is not dropped for it. It counts ticks: at 8x speed 1,800 are
  under four seconds, and a game that plays fast sets it higher.

Going back. `Host::resume_from(tick, slots)` after restoring an earlier state on the host
(`sim::resume_from` takes snapshot bytes, `sim::resume_session` a sim that loaded a save or
sought a replay).

- Every player and watcher gets that state as a late joiner does, and keeps its slot.
- The roster is corrected by the first frame: it lets go every slot the state holds, then
  joins those here now. It is ordinary frame data, so a recording holds it. Players send their
  held actions again in full.
- Packets of the ticks that no longer count are still on their way. A session has a line
  number, one more each time it goes back, in frames and welcomes: a client runs no frame of a
  line it was not welcomed to. Hash messages name the welcome they follow, and inputs wait for
  the new one.
- `SessionRecording` is the recording any peer may keep: a state and the frames after it, up to
  a byte limit. `start` at an earlier tick cuts it there. It keeps the state gone back to,
  because a save of another run does not follow from the frames before it.

The protocol version is 3: a build before this one is refused by name, as in 0812.

## Why not

- The speed in each frame: every peer has it in its world already, and a second copy can differ.
- Slowing the whole session to its slowest player: one machine would set the speed of eight. A
  game that wants it reads `Host::lag` and sets `TimeControl`.
- Lag as a plain count of ticks: at 8x and 200 ms every player would be "behind" by 96.
- A new session for going back: players would lose slots, tokens and the lobby.
- Trimming old frames by tick alone, without a line number: a repeated frame of the old tick
  120 looks like the new one. With the check taken out, two tests in `one_speed.rs` fail.

## Measured

`engine-net --test one_speed`: four peers, 80 ms, 20 ms jitter, 5% loss. 1x, 8x, paused and 0.5x
with a hash on every tick agree, and only the late joiner is reported. A client at half speed
is reported within 120 ticks and dropped between ticks 600 and 700 with a limit of 300. Going back
36,000 ticks, and 3 ticks with old frames in flight on twelve seeds, ends equal on every peer
and in every recording.
