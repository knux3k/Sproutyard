# 0810: Large shared worlds for up to eight players, planned as NET-17 to NET-24

Date: 2026-12-24. Status: accepted. On decisions 0210 (host-stamped lockstep), 0572
(`serve`), 0573 (watchers), 0575 (desync reports), 0576 (host migration), 0577 (rejoin),
0570/0571 (join codes, relay), 0578 (replay seek), 0340/0357 (time control), 0073/0076
(saves), 0646/0647 (determinism matrix) and the unmerged online-play fixes 0775. Focuses 1
(modularity), 3 (performance).

## Problem

A game wants up to eight players, headset and desktop together, in one large simulated
world (terrain, fluids, weather, thousands of crowd rows) on lockstep. Players join and leave
a running world; the world is hosted by one player or kept for weeks by a dedicated server
with nobody connected, and one save moves between the two. Lockstep, late join, rejoin,
migration, watchers, desync reports, the relay and `serve` carry most of it. This record
says what the code did on 2026-12-24 (main a7de1f7, plus 0775 where named) and plans the
rest.

## Decision

- Eight packages on a new page, `docs/ai/roadmap/network-3.md` (the network pages are near
  their size limit), with numbers 0811 to 0819 set aside on their `Decision numbers` lines:
  NET-17 a host that holds no slot, NET-18 streamed values and poses with stated rounding,
  NET-19 a server that keeps its world, NET-20 joining a big world, NET-21 sessions from
  inside a game, NET-22 a dedicated server reached by join code, NET-23 one speed for
  everyone and slow machines, NET-24 same bits for a big world on every machine.
- All of it stays general: sessions, slots, streams, saves. Poses are a stream kind, not
  hands; the engine names no role, body part or game.
- Every package starts after 0775 is on main and keeps one wire version: a host refuses a
  peer of another version with a reason.
- Order: NET-17, then NET-18, then NET-20 (one thread at a time in `lockstep.rs`); NET-19,
  NET-22 and NET-24 beside them; NET-23 after NET-17; NET-21 last.

## What the code did (answers)

Measured on the cloud container (4 cores), release builds.

**M1, eight players beside a server.** `Host::new` always puts the host in slot 0
(`slots` starts with it and the first frame's roster joins it), `serve` refuses `players`
above 7 and counts players as `slots().len() - 1`. A host with no slot needs a flag in the
host, a roster without it and a migration rule that ignores it: NET-17.

**M2, a server that keeps a world.** `serve` loads a scene and a seed, ticks with nobody
connected, and has no save, load or stop-time save. The save machinery exists (atomic write,
backup, a writer thread, migrations, saves in parts) but is not wired to sessions; a server
save would load in single player today only by hand. Ticks are `u64` (no overflow in any
real run); clocks kept in `f32` lose whole ticks long before weeks of 60 a second (an
animation clip time made from `tick as f32` is one). A returning player gets a whole
snapshot like any join, its slot back within the rejoin grace time. NET-19.

**M3, joining a big world.** A snapshot is `Sim::save_state` (the scene as JSON text plus
module bytes) made on the host's tick, sent as one reliable message of at most 64 MiB in
1,100-byte fragments, 48 in flight per peer, sent as a burst with no pacing. Measured (after
120 ticks):

| Scene | Snapshot | Of it scene text | Deflate level 1 | Made on the tick | Restore |
| --- | --- | --- | --- | --- | --- |
| `nav-crowd-10k` (10,000 crowd rows) | 4.88 MB | 0.50 MB | 2.48 MB | 26 ms | 52 ms |
| `planet-crowd` | 3.43 MB | 3.05 MB | 0.39 MB | 134 ms | 117 ms |
| `round-world-scale/crowd` | 1.39 MB | 0.11 MB | 0.91 MB | 5.9 ms | 62 ms |
| `round-world-scale/sea` | 1.03 MB | 1.03 MB | 0.26 MB | 3.9 ms | 161 ms |
| `weather-front` | 0.58 MB | 0.58 MB | 0.20 MB | 2.2 ms | 19 ms |
| `terrain-valley` | 0.36 MB | 0.01 MB | 0.13 MB | 0.9 ms | 13 ms |

A world with terrain, a sea, weather and 10,000 crowd rows is about 8 MB raw and 3.5 MB
compressed. The reliable window gives about 1.4 Mbit/s at a 300 ms round trip, so 8 MB takes
about 45 s even on a 5 Mbit/s link, each 53 KB burst queues ahead of every other player's
frames, the host's tick stops for the 25 to 135 ms the snapshot takes, and the joiner sees
nothing until the last byte. NET-20: snapshot off the tick, compressed, paced, with progress.

**M4, hands as input.** Input is action changes: 7 bytes per change in a frame, 6 in a
batch; batches repeat until acknowledged and frames are sent from the client's acknowledged
tick on. `net_simulate`, 16 actions changing on most ticks, 150 ms, 20 ms jitter, 5% loss,
3,600 ticks: on main, 2 players fall 2,235 ticks behind and 8 never finish; with 0775 (up to
four frame datagrams per flush) 2 players stay within 12 ticks, but 8 end 2,414 ticks behind,
the host sending 74 KB a tick (35 Mbit/s) and each client about 1.6 Mbit/s. Packets never
overflow (they are cut at 1,150 bytes), the delay grows instead. There is no pose input with
stated rounding: XR poses are eight raw `f32` actions per tracked source
(`xr.<source>.px` ... `qw`, `tracked`), set by the runtime each frame. A headset samples its
controls for each frame's predicted display time and queues them for the next tick, so a
90 Hz headset on a 60 tick session sends the latest sample at each tick; the tick never sees
the samples in between. NET-18: streams that send only the latest rounded value, frames sent
newest first, targets of 64 kbit/s up and 512 kbit/s down per player.

**M5, a session from inside a game.** engine-sdk's supported surface has nothing of
`engine-net`; sessions run only in the headless `netplay` and `serve` commands (and
`net_simulate`). The window and headset loops pace and step the sim themselves; their hooks
(`WindowHooks`, `XrHooks`) can take the input but cannot decide which ticks run. A game can
depend on `engine-net` directly and drive `Host` and `Client` by hand, but would have to
write its own real-time loop, transport set-up and migration handling. NET-21.

**Same bits everywhere.** The determinism workflow (nightly) runs 31 scenes for 10,000 ticks
on debug, release and distribution builds; job threads 1, 3, 16 and all; with and without
FMA (`x86-64-v3`); x86-64 and ARM64; Linux and Windows, and compares every hash. Its scenes
cover crowds (`nav-crowd-10k`, `planet-crowd`), terrain only through the navigation ground
seam, physics and scripts; no fluid and no weather. Fluids and weather check their bits
across thread counts inside their own crate tests, on whichever machine runs them. Nothing
runs fluids, crowds, terrain and weather together, nor for hours, nor pins the CPU maker of
a runner (hosted runners are whatever GitHub gives). The nightly netplay soak runs an hour on
one machine. NET-24.

**One speed.** `TimeControl` (pause, slow, fast) is sim state, so a change made through
input happens at the same tick on every peer, and clients already run frames as they come.
But the `netplay` and `serve` host loops pace by a fixed `tick_us` and ignore it, so the
speed does not change in a session today. A game need not step its own systems several
times a tick once the host's pace follows `TimeControl`: NET-23.

**A slow machine.** A client runs every frame it has (more per step when it is behind) and
the host never waits. The host's only sign is `Host::slowest_needed`; a client is dropped
65,536 ticks (about 18 minutes) behind, with no event before. NET-23 adds `Behind` and
`Caught` events on both sides and a session limit.

**Server by join code.** No. `serve` refuses `relay` with a message from before NET-4, and no
command joins by code (`CodeLink` is a library only). The relay takes 16 members a room.
NET-22.

**Replay in a session.** Every peer runs the same frames, so any peer can keep the
recording (the desync recorder does so for its window) and `replay_record` can record a
session's frames; nothing writes a whole session's recording on each peer yet. A host can
resync each client with a snapshot (`Host::resync`), which is the mechanism for going back,
but there is no call that restores the host to an earlier tick and resyncs everyone at once.
NET-23.

**What waits for two machines on different networks (OWN-6).** Every number above and in
the packages is measured in one machine through simulated links (`udp::Conditioned`,
`NatNet`). Real routers (direct paths through address translation, relay fallback), real
bandwidth limits and queues for the 5 Mbit/s join and the bytes-per-player targets, and a
Windows headset beside a Linux desktop and a Linux server on different CPU makers for hours
are owner sessions. The determinism matrix covers the processors and systems in CI, not the
link.

## Why not

- Rollback (NET-2) or server authority (NET-12) for this game: eight players and a large
  world want one simulation that every peer runs from inputs, and lockstep sends inputs only;
  the costs above are in how lockstep sends them, not in lockstep.
- Raising `MAX_UNRELIABLE` or the reliable window: a datagram above about 1,200 bytes is
  fragmented or dropped on common paths, and a larger window is a larger burst.
- Rounding poses inside each game: every game would pick its own step and some would round
  differently on different machines; the engine states one.

## Later: a long skip (added the same day)

A game asked how years may pass without running the full game. The answer: never move the
tick count past ticks (frames, timers and the far-tick `f32` clocks all depend on it); run
the skip as ordinary ticks, one per skipped day, with the date in the game's own state and
randomness from a seed of the world and the day, replacing `SimRng` from a system. Hashes,
replays, saves, late joiners and every peer skipping on the same tick then need nothing new;
NET-23's session speed makes a skip quick in real time. Two engine packages make it cheap,
planned and waiting for a game's ask: CORE-12, modules that rest by name (0876), then WLD-27,
big world changes spread over ticks in a fixed order (0877).

