# Roadmap: networking, third page: large shared worlds (NET)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-24 (decision 0810), when a game asked for up to eight
players in one large simulated world on host-stamped lockstep (decision 0210), headset and
desktop players together, hosted by a player or kept by a dedicated server that runs for
weeks, with one save that moves between the two. Decision 0810 holds what the code did and
did not do at the time, measured. Decision numbers: 0811 to 0819 are set aside for these
packages and named on each one's `Decision numbers` line (the roadmap's own range is used
up).

## Area rules

- The rules of [network.md](network.md) hold. The engine knows sessions, slots, streams and
  saves, never what a player is in the game: no package here names a game, a role or a body
  part. A headset's hands are "two tracked poses and two amounts" like any other stream.
- **Built on decision 0775.** Every package here starts from main with the online-play fixes
  of 0775 on it (input checks on the host, up to four frame datagrams per flush, a frame too
  large for a datagram sent once reliably, a new reliable wire with stream numbers). A thread
  that finds 0775 not on main stops and says so.
- **One wire version.** Packages that change the lockstep wire (NET-17, NET-18, NET-20) bump
  one session version byte that `HELLO` carries, and a host refuses another version with the
  existing `REFUSE` and a reason. No package keeps two encodings alive.
- **The host never waits** (decision 0210). Nothing here makes the host's tick depend on a
  client, a disk or a send; work that may take longer than a tenth of a tick runs off the
  tick path, and the package measures the host's longest tick while it happens.
- **Stated numbers.** Each package states its bytes per player per second, its longest
  host tick and its time to join in its Proof line, measured in release on the cloud
  container (4 cores) through `udp::Conditioned` links, and names what only OWN-6 (two
  machines on different networks) can confirm in its Unchecked line.
- **Headset frame.** 90 frames a second (11.1 ms) on the headset player's machine. Session
  work on a player's machine stays under 0.5 ms a frame on average and under 2 ms for any
  frame, joins included.

## Order

NET-17 first (small; every proof below uses it). NET-18 after NET-17 and NET-20 after NET-18
(all three change `lockstep.rs`: one thread at a time there). NET-19, NET-22 and NET-24 may
run beside them (`serve.rs`, `netplay.rs`, the relay link, the determinism workflow). NET-23
after NET-17. NET-21 last: it puts the API the others settle on into engine-sdk.

## NET-17 A host that holds no slot

- Status (NET-17): done 2026-12-24, PR 560, level usable
- Proof (NET-17): cloud Linux, 4 cores. `engine-net --test server_slots` (7): eight players beside a host with no slot, a full session refused, a player taking over from a silent server keeps its slot. `engine-cli --test serve_e2e`: nine processes (a server and eight players) for 36,000 ticks over a simulated bad link, equal hashes. Decision 0811.
- Unchecked (NET-17): real routers (OWN-6); Windows.
- Tier: Opus. Size: M. Wave: 3.
- Needs: NET-5.
- Decision numbers: 0811.
- Touches: `crates/engine-net/src/lockstep.rs`, `crates/engine-cli/src/serve.rs` and
  `netplay.rs`, `crates/engine-cli/tests/serve_e2e.rs`, `net_simulate`.

**Why.** `serve` is the lockstep host of `netplay host` with no player of its own, but it
still takes slot 0 (the first `Join` of the first frame) and refuses `players` above 7, so a
dedicated server carries seven players where a hosted session carries eight.

**Build.** `LockstepConfig::host_plays` (default true: today's bytes and hashes). With it
false the host joins no slot, `max_players` slots all go to clients, `Host::set_local` does
nothing, `NetPlayers` never lists the host, and host migration picks the
lowest slot among the players as before (a server that dies hands the session to a player
host, which then holds its own slot). `serve` sets it false and takes `players` up to
`max_players`; its status line and report count players without subtracting one. A client
needs no change beyond reading a roster with no slot for the host.

**Done when.** `serve` and 8 `netplay join` processes over UDP at 150 ms, 20 ms jitter, 5%
loss run 36,000 ticks with equal hashes and no desync, with two leaves and two late joins
(one a rejoin with its token) on the way; a ninth player is refused with a reason; the
existing `netplay_e2e`, `session`, `migration` and `coming_back` tests keep their hashes
(a host that plays is unchanged); `net_simulate` takes `host_plays: false`.

## NET-18 Streamed values and poses with stated rounding

- Status (NET-18): done 2026-12-24, PR 569, level usable
- Proof (NET-18): cloud Linux, 4 cores. `engine-net --test streams` (3): eight players, two poses and two grips each, 75 to 95 ms each way, 5% loss, 1% duplicates, 3,600 ticks: 37 kbit/s up and 307 down a player, stream age at most 101 ms, largest datagram 888 bytes; the decoded bits pinned; an older protocol refused. 16 changing actions without streams: 8 players at most 35 ticks behind (2,414 before). `serve_e2e` nine processes streaming; `netplay_e2e`. Decisions 0812, 0813.
- Unchecked (NET-18): real headset hands over a real network; Windows.
- Tier: Opus. Size: L. Wave: 3.
- Needs: NET-17.
- Decision numbers: 0812, 0813.
- Touches: `crates/engine-net/src/lockstep.rs`, `sim.rs` and `wire.rs`, a new file
  `stream.rs` in `crates/engine-net/src/`, `crates/engine-xr/src/pose.rs` (names only),
  `net_simulate`, `crates/engine-cli/tests/serve_e2e.rs`.

**Why.** Measured in decision 0810: an action that changes on every tick goes as an
action change (7 bytes in a frame, 6 in an input batch) and every batch is repeated until it
is acknowledged. Eight players with 16 changing values each make frames of about 900 bytes
(one frame per datagram) and input batches of 98 bytes, about 20 of them unacknowledged at
150 ms. Clients then get at most four frames per round trip (0775) and send at most 11
batches per packet. `net_simulate` with 0775, 150 ms, 20 ms jitter, 5% loss, 3,600 ticks:
2 players stay within 12 ticks; 8 players end 2,414 ticks (40 s) behind the host, which
sends 74 KB a tick (35 Mbit/s). Pose values are also raw `f32` from each runtime, so
nothing states their rounding.

**Build.**
1. Streams: `LockstepConfig::streams` names groups of actions whose latest value is what
   counts, each with a kind and a rounding stated in the type: `pose` (position in steps of
   1/8192 m within a range the game sets, at most plus or minus 4 m from its origin;
   rotation as the three smallest components in steps of 1/32767 of 1/sqrt(2) and the index
   of the largest, its sign made positive) and `amount` (0 to 1 in steps of 1/255, or a
   range in 65,535 steps). The sender rounds; every peer decodes the same integers with the
   same operations (an integer times a power of two, one square root), so the values the sim
   reads are the same bits everywhere.
2. A client sends the latest rounded value of each stream in every input packet and never
   repeats an old one; the host stamps the latest it has into each frame when it differs
   from the last one stamped for that slot. Buttons and other actions keep the batches of
   today.
3. Frames: the host sends each client the newest frames first, each frame in two or three
   consecutive packets (enough for 5% loss), and frames from the client's acknowledged tick
   again only when that tick has not moved for a resend time, so a client never waits a round
   trip per few frames. Streams take a compact encoding in the frame (slot, stream, rounded
   integers).
4. `net_simulate` and `netplay join` gain a `--streams` test input (two moving poses and two
   amounts per player). The XR pose actions (`xr.left_grip.px` and the rest) are a ready-made
   pair of streams a game names in its session settings; a headset samples them once per tick
   at the tick's display time (decision 0810, answer M4).

**Done when.** The 8-player run of NET-17 carries two streamed poses and two amounts per
player at 60 ticks a second: equal hashes; no datagram over 1,150 bytes; the time from a
client's sample to the frame it is stamped in stays within one round trip plus two ticks for
the whole run (no growth); bytes per second per player up and down are stated and at most
64 kbit/s up and 512 kbit/s down; a test shows a pose rounded on one machine decodes to the
same bits as a table of pinned values; buttons still never merge a press and release.

## NET-19 A server that keeps its world

- Status (NET-19): done 2026-12-25, PR 578, level usable
- Proof (NET-19): cloud Linux, 4 cores. `engine-cli --test serve_saves` (2): SIGTERM, then an hour of game time from the save ends on the unbroken run's hash; the same file opens in single player to the server's start hash; a player joins the kept world; five SIGKILLs while saving each leave a save that loads. `engine-cli --test long_ticks`: the hash set's scenes from ticks 2^32 and 145,152,000 match on 1 and 4 threads. Decision 0814.
- Unchecked (NET-19): Windows (no SIGTERM in the test); shader time far out (NET-24).
- Tier: Opus. Size: M. Wave: 3.
- Needs: NET-17, NET-5.
- Decision numbers: 0814.
- Touches: `crates/engine-cli/src/serve.rs` and `netplay.rs`, `crates/engine-save/src/`
  (reads only, unless a seam is missing), a new test file in `crates/engine-cli/tests/`.

**Why.** `serve` starts from a scene and a seed and has no word about saves. Saves exist
(decision 0076: atomic writes with a backup, a writer thread that costs the tick only a copy,
decision 0073), but nothing ties them to a session.

**Build.**
1. `serve` config: `load` (a save file or slot to start from, instead of `scene` and `seed`),
   `save_dir` and `save_slot`, `save_every_s`. Saves go through `SaveWriter` (the tick pays
   the state copy, measured and stated; the file is written on its thread) and once more on a
   clean stop before the process ends; the status line reports the last save's tick, bytes
   and time. `netplay host` takes `--load` the same way.
2. One file everywhere: the save a server writes opens in `netplay host`, in single player
   (`run`, the window and the headset loops) and back in `serve`; `NetPlayers` and the
   input module's per-player actions are cleared on load, so a world saved with players in
   it starts with none, and players join by snapshot.
3. A long-running world: the server keeps ticking with nobody connected (as today). A test
   starts sims at tick 4,294,967,296 and at four weeks of 60 ticks a second (145,152,000)
   through a save with that tick and runs the hash set's scenes: hashes equal to the same run
   from that save on another thread count, and a list in the decision record of every clock
   kept in `f32` that loses whole ticks there (an animation clip time made from `tick as f32`
   is one) with its fix or its stated limit.
4. What a returning player receives is a snapshot of the world as it is (as any join); a
   rejoin within the grace time keeps its slot (0577).

**Done when.** A test runs `serve` from a save with no players for an hour of game time,
takes a join, stops on SIGTERM, starts again from the save it wrote, and ends on the hash of
one unbroken run of the same length and inputs; a kill (SIGKILL) during a save write, at
several points of the write, leaves the last good save loadable; the same file opens in
single player and in a hosted session to the same hash; the long-tick runs above pass.

## NET-20 Joining a big world

- Status (NET-20): done 2026-12-24, PR 572, level usable
- Proof (NET-20): cloud Linux, 4 cores. `engine-net --test big_join` (2): 5.68 MB world packed to 0.80 MB, joined in 5.0 s over 5 Mbit/s at 5% loss, progress at least every 0.63 s, the others no further behind; a packed bomb refused. Release: the tick's copy 17 ms for `nav-crowd-10k` (whole snapshot was 29 ms), 1.6 ms for `planet-crowd` (124 ms). Decisions 0815, 0816.
- Unchecked (NET-20): copy-on-write capture under 1 ms (waits for NET-24's numbers); a real network.
- Tier: Opus. Size: L. Wave: 3.
- Needs: NET-18.
- Decision numbers: 0815, 0816.
- Touches: `crates/engine-net/src/lockstep.rs`, `reliable.rs` and `sim.rs`,
  `crates/engine-core/src/sim.rs` (a capture for snapshots, if `capture_state` does not
  serve), `crates/engine-cli/src/netplay.rs`.

**Why.** Measured in decision 0810: a snapshot is the scene text (JSON) plus module bytes,
made on the host's tick in one piece and sent as one reliable message. 10,000 crowd rows
alone are 4.9 MB and take the host 26 ms to make; a round-world crowd scene 3.4 MB and
134 ms. The reliable layer sends 48 fragments per round trip as one burst with no pacing
(about 1.4 Mbit/s at 300 ms), so 8 MB takes about 45 s and each burst queues in front of
the other players' frames. The joining player sees nothing until the last byte.

**Build.**
1. Off the tick: the tick pays only for a state copy (`Sim::capture_state`, as saves do);
   scene text, module bytes and compression are made on a worker thread, and the welcome
   goes when they are ready. The joiner's frames from the capture tick on are kept for it
   meanwhile (they are already, up to `MAX_HISTORY`).
2. Smaller: the snapshot is compressed (deflate through the `flate2` crate already in the
   lock file, or a smaller pure-Rust choice argued in the record), with a size limit on
   decompression as on every decoder.
3. Paced: snapshot bytes are sent in pieces at a rate the session sets (bytes per second
   per joiner, default leaving room for every frame), after the frames of each flush, never
   in a burst larger than a few datagrams; a send queue that cannot keep up slows the
   snapshot, not the frames.
4. Progress: the welcome carries the total size first; the client reports
   `SessionEvent::JoinProgress { received, total }` and the host the same per joiner.

**Done when.** A stated large world (terrain tiles, a fluid field, weather and 10,000 crowd
rows together, with its snapshot size stated raw and compressed) is joined over a 5 Mbit/s
link at 150 ms and 5% loss within a stated time (target 20 s); during the join no other
player's time from stamp to arrival grows by more than two ticks and the host's longest
tick stays within its budget; the joiner reports progress at least once a second; a
snapshot that decompresses past its limit is refused.

## NET-21 Sessions from inside a game

- Status (NET-21): done 2027-01-01, PR 667, level usable
- Proof (NET-21): cloud Linux, 4 cores. `examples/session-game`: test `sessions`, three processes host, join by code, roster, leave, come back, host leaves, no hash different; test `live`, a simulated headset and an X11 window each in a session with a game without a screen, 300 ticks, equal hashes. `engine-net --test session_type` (2). `engine-sdk --test surface`. Decision 0817.
- Unchecked (NET-21): a real headset; Windows; a rejoin by code after the host changed; more than three players on this path.
- Tier: Opus. Size: L. Wave: 3.
- Needs: NET-17, NET-18, NET-22, NET-23.
- Decision numbers: 0817.
- Touches: `crates/engine-sdk/src/lib.rs` (surface), a new file `session.rs` in
  `crates/engine-net/src/`, `crates/engine-render/src/window.rs` and
  `crates/engine-openxr/src/lib.rs` (one hook each), `docs/ai/reference/surface.txt`.

**Why.** Sessions run only from the `netplay` and `serve` commands, headless. engine-sdk
exposes nothing of `engine-net`; the window and headset loops pace and step the sim
themselves, and their hooks can feed input but cannot say which ticks run. A game cannot
host, join by code, leave or follow a migration from its own menus with a headset running.

**Build.** A `Session` type (owns its transport and its `Host` or `Client`; no generics in
its API): host on an address or by join code, join by address or code, watch, leave,
`poll(now)`, events, `set_local`, the frames due, and the roster: slot, peer, a player label
the joiner sends in its hello (bounded text, not authenticated), and whether the slot is
this machine. Migration is followed inside it. One hook in each real-time loop
(`WindowHooks`, `XrHooks`) hands the tick decision to the session: how many ticks run this
frame and which frame each applies; without it the loops run as today. Everything in
engine-sdk's supported surface with a doc example; the multiplayer skill page points to it.

**Done when.** A test game crate on engine-sdk hosts, is joined by code by a second process,
reads the roster, leaves, rejoins and follows a host migration, all from its own code,
headless; a headset run (simulated runtime, decision 0190) and a window run step only
frames the session hands them, with equal hashes against a headless peer; the surface test
lists every new name.

## NET-22 A dedicated server reached by join code

- Status (NET-22): done 2027-01-01, PR 664, level usable
- Proof (NET-22): cloud Linux, 4 cores. `engine-relay --test code_session` (4, virtual time): eight players behind cone and symmetric routers, 3,600 ticks, six direct, two by relay, a relay restart in the middle, equal hashes; an empty server for an hour, then a restart and a join. `engine-cli --test serve_by_code` (2): `serve` and eight `netplay join --code` processes over UDP, a ninth by the new code. Decision 0818.
- Unchecked (NET-22): real home routers (OWN-6); Windows; the two-process relay test runs the relay on a thread, not its program.
- Tier: Sonnet. Size: M. Wave: 3.
- Needs: NET-4, NET-5.
- Decision numbers: 0818.
- Touches: `crates/engine-cli/src/serve.rs` and `netplay.rs`,
  `crates/engine-net/src/code_link.rs` (only if a seam is missing),
  `crates/engine-cli/tests/serve_e2e.rs`.

**Why.** NET-5's pending part. `serve` still refuses any `relay` with a message from before
NET-4, and no command joins by code: `CodeLink` exists only as a library.

**Build.** `serve` config `relay` (address) opens the session over `CodeLink::host` with up
to `max_players` members, prints the join code in its status line and keeps the room while
nobody is connected (the relay forgets a silent room, so the server keeps it alive and opens
a new one with a new code if it is lost, reported). `netplay join --code` and
`netplay host --relay` do the same for players. Code links and plain UDP give the same
hashes.

**Done when.** `serve` with a relay (`sproutyard-relay` in another process) and 8 clients
joining by code over simulated address-translating routers (`NatNet`) run 3,600 ticks with
equal hashes, one by relay and one direct at least; the server survives an hour with no one
connected and a relay restart, and still takes a join (by its new code if it had to change).

## NET-23 One speed for everyone, and slow machines

- Status (NET-23): done 2027-01-01, PR 663, level usable
- Proof (NET-23): cloud Linux, 4 cores. `engine-net --test one_speed` (8): 1x, 8x, paused and 0.5x with a hash on every tick, a client at half speed reported within 120 ticks and dropped at its limit, 36,000 ticks back, 3 ticks back with old frames in flight, every peer's recording replayed to the final hash. `engine-cli --test netplay_e2e`: two processes at 4x. Decision 0819.
- Unchecked (NET-23): a real network; Windows; a headset's tick cost in `Host::lag`.
- Tier: Opus. Size: M. Wave: 3.
- Needs: NET-17.
- Decision numbers: 0819.
- Touches: `crates/engine-net/src/lockstep.rs`, `crates/engine-cli/src/netplay.rs`,
  `net_simulate`.

**Why.** `TimeControl` (pause, slow, fast; 0340) is sim state, so it changes on every peer
at the same tick, but the host loops of `netplay` and `serve` pace by a fixed `tick_us` and
ignore it. A client that cannot keep up falls behind with no word to the game and is
dropped only 65,536 ticks (18 minutes) behind. Nothing lets a session go back to an earlier
tick together.

**Build.**
1. The host's pace follows `TimeControl` the way the window loop's does (decision 0357); a
   frame carries nothing new, as clients already run what arrives.
2. Lag: clients report in their input packets how many ticks they hold unrun and how long
   their last ticks took; the host raises `SessionEvent::Behind { slot, ticks }` past a
   session threshold and `Caught` again, keeps it in the roster for the game, and drops a
   player after `max_lag_ticks` (session setting, default 30 seconds of ticks) instead of
   `MAX_HISTORY`. A client raises the same for itself, so a game can lower its own drawing
   cost or warn its player.
3. Going back together: `Host::resume_from(snapshot)` (a save, or a `replay_seek` result):
   the host restores, every player and watcher gets a resync welcome at that tick, and the
   recording each peer keeps (any peer may keep one: the frames are the same everywhere)
   is cut at that tick.

**Done when.** A session at 8x fast forward and at pause keeps equal hashes, and the tick at
which the speed changed is the same on every peer; a client slowed to half speed is
reported within two seconds and dropped at its limit while the others stay in step; a
session resumes from a tick ten minutes back and every peer ends on the hash of a straight
run from that save; each peer's own recording replays to the session's final hash.

## NET-24 Same bits for a big world on every machine

- Status (NET-24): done 2027-01-01, PR 665, level usable
- Proof (NET-24): `examples/shared-world.scene.json` in the hash set and the stability suite; the weekly hour (216,000 ticks, run 53085465604) agreed on all five axes. A fluid constant changed from 4 to 5 in one build: `state_hashset` names tick 117 and the water's field. Found and fixed: water beside a dig differed after a restore (decision 0997, test `coarse_dig`).
- Unchecked (NET-24): the hour again with the fix of 0997 (the next weekly run does it).
- Tier: Sonnet. Size: M. Wave: 3.
- Needs: TLS-12.
- Decision numbers: none.
- Touches: `determinism/hashset.json`, a new example scene, `.github/workflows/determinism.yml`.

**Why.** The determinism matrix (TLS-12: debug, release and distribution builds; 1, 3, 16
and all job threads; with and without FMA; x86-64 and ARM64; Linux and Windows) runs 31
scenes for 10,000 ticks, and none of them holds fluids or weather; crowds and terrain appear
only on their own. Fluids and weather have thread-count tests inside their crates, on one
machine at a time.

**Build.** An example scene that runs terrain tiles, a fluid field over them, weather with
rain and wind, scatter and 2,000 crowd rows in one world, added to the hash set; a weekly
axis that runs it for 216,000 ticks (an hour) on each runner of the matrix with job threads
1, 4 and all. The scene stays small enough for the nightly 10,000-tick run to stay under
its time.

**Done when.** The nightly and weekly runs are green on every axis; a deliberately changed
fluid constant on one axis is caught and named by `state_bisect` at its first tick.
