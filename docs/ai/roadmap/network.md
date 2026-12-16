# Roadmap: networking and platform services (NET)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0565 to 0584 (spare: none; 0579
to 0582 are lent to WLD-16, WLD-17 and WLD-18, decision 0334; 0583 and 0584 went to NET-11
and NET-12). Server-authoritative play continues on [network-2.md](network-2.md).

## Area rules

- Nothing in `crates/engine-net/src/` reads the clock: callers pass `now` in microseconds,
  so every protocol is testable in one process (`simulate`, the `net_simulate` operation).
  Keep it that way; a test that needs a real socket or a second machine is extra, never the
  only proof.
- The simulation stays deterministic and unaware of the network: frames become per-player
  actions `p<slot>.<action>` (decision 0211) and `NetPlayers`. A feature that needs the
  simulation to know about latency, peers or addresses is a design smell: escalate.
- Bytes from the network are hostile. Every decoder has a size limit, never panics, and is
  fuzzed (TLS-8). Limits such as `DEFAULT_MAX_MESSAGE` are part of the protocol.
- A protocol change bumps a version that both sides check, with a clear refusal message.
- Store libraries are optional crates behind the traits in
  `crates/engine-platform/src/lib.rs` (the offline backend is the default and the test
  backend). C calls need the owner's review (the Steam crate was reviewed that way).
- Real-network and store checks are owner sessions ([owner.md](owner.md)); state plainly in
  your `Unchecked` line what has only run in one process.

## NET-1 Two processes, real sockets, bad network

- Status (NET-1): done 2026-12-09, PR 281, level usable
- Proof (NET-1): `cargo test -p engine-cli --test netplay_e2e two_processes`: host + 2 client processes over UDP, 150 ms, 20 ms jitter, 5% loss, 1% dup per socket, 36,000 ticks, late join by snapshot, a vanished client; hashes equal, 0 desyncs, 64 s on a 4-core cloud container. `udp::tests::conditioned_*`. Nightly hour run in `stability-soak.yml` (decision 0565).
- Unchecked (NET-1): two machines on different networks (OWN-6); the Windows and nightly runs until main's next full run.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0565.
- Touches: `crates/engine-cli/tests/netplay_e2e.rs`, a CI job, `crates/engine-net/src/udp.rs`.

**Why.** UNVERIFIED.md: networking has run over an in-process link and loopback UDP only. The
first step that needs no second machine is two operating-system processes with real
sockets and injected trouble.

**Build.** A test that starts a host and two clients as separate processes of the
`sproutyard` binary over UDP on one machine, with the link conditions wrapper (delay,
jitter, loss, duplicates) on each socket, plays the co-op example for ten minutes of game
time with a late join and a dropped client, and compares final hashes. A longer run in the
nightly workflow.

**Done when.** The test is green on Linux and Windows CI under 5% loss and 150 ms delay;
logs are bounded; UNVERIFIED.md is narrowed to "two machines" and "a store client".

## NET-2 Rollback play for fast action

- Status (NET-2): done 2026-12-13, PR 426, level slice, OWN-6 pending
- Proof (NET-2): cloud Linux. `cargo test -p engine-net --test rollback` (10 min, 2 players, 120 ms, 2% loss: hashes equal, ~6 rollbacks/s, depth <=9); `-p engine-cli --test rollback_play` (duel over net_simulate; rewinds equal a straight run; module state reported); `--release --test engine_budgets rollback_budgets -- --ignored` (1,000 entities: checkpoint 0.39 ms, rewind 4.1 ms; budgets 1/8 ms); `rollback::tests`, `rollback_sim::tests`; stability `rollback-duel`. Decisions 0566-0568.
- Unchecked (NET-2): rollback over real sockets or two machines (OWN-6); a person feeling the input lag; Windows; the long stability run until main's next full run.
- Tier: Opus. Size: L. Wave: 2.
- Needs: TLS-12 (the determinism matrix), SCR-2 (the module state warning).
- Decisions: 0566, 0567, 0568.
- Touches: `crates/engine-net/src/rollback.rs` and `rollback_sim.rs`,
  `crates/engine-core/src/sim.rs` (cheap snapshots), `crates/engine-net/src/simulate.rs`.

**Why.** Lockstep waits for every player's input, so each player feels the slowest link.
Fighting, sports and fast platform games need to act at once and correct later.

**Build.** A session mode that runs the local player's input immediately, guesses remote
input (repeat the last), keeps snapshots of the last ticks, and on a wrong guess restores
and re-runs. Effects from re-run ticks are not presented twice: only confirmed ticks feed
sound and one-shot visuals, or predicted ones are cancelled by id. Settings for input delay
and the largest rollback. `net_simulate` gains the mode and reports rollbacks per second,
depth and re-run cost.

**Done when.** With 120 ms delay and 2% loss, local input shows on the next tick and all
peers agree on confirmed hashes for ten minutes; snapshot plus restore of a 1,000-entity
scene meets a stated budget; a script with hidden module state is reported; a small
two-player example and a stability mode exist.

## NET-3 Server-authoritative play: design first

- Status (NET-3): done 2026-12-16, PR PRNUM, level slice
- Proof (NET-3): decision 0569 (design record: roles, replication per type and entity, deltas, prediction, drawing the past, lag-allowing hits, budgets); packages NET-11 to NET-16 on [network-2.md](network-2.md). `cargo test -p engine-cli --test repo_hygiene --test doc_budget`, cloud Linux.
- Unchecked (NET-3): a design only: no code, so every number in it is an estimate until NET-11 to NET-16 measure it.
- Tier: Opus (design record only). Size: M. Wave: 3.
- Needs: NET-1.
- Decisions: 0569.
- Touches: `docs/decisions/` only.

**Why.** Shooters and larger worlds cannot use lockstep: one slow or cheating peer spoils
it, and every peer simulates everything. The host-owned mode in
`crates/engine-net/src/hosted.rs` (the host runs the world and streams it; guests send
poses and requests) is the seed of the alternative.

**Build.** A decision record, not code: what is replicated and how it is chosen per
entity; delta encoding; prediction and correction for the local character; drawing remote
entities slightly in the past; hit checks that allow for delay; bandwidth budgets; how
scripts stay the same in single-player. It ends with a list of packages (each at most L)
for the next plan refresh.

**Done when.** The record is merged and the roadmap index lists the new packages.

## NET-4 Connecting without a store

- Status (NET-4): done 2026-12-14, PR 461, level slice, OWN-6 pending
- Proof (NET-4): cloud Linux, 4 cores. `cargo test -p engine-relay`: `--test join_code` (8: two cone routers go direct, a symmetric one stays on the relay, 20 s of reliable traffic both ways; tampered and replayed packets dropped; wrong code, full room, host leaving; Noise matches `snow` both ways), `--test relay_memory` (1,000 idle rooms: 230 KB of tables, bound 320 KiB; all expire after), `--test relay_process` (the program on 127.0.0.1, two UDP players, direct, SIGTERM), `--test hostile` (3 x 10,000 cases). Decisions 0570, 0571.
- Unchecked (NET-4): real routers and two networks (OWN-6); Windows; IPv6 direct paths; `serve` registering with a relay (NET-5's pending part).
- Tier: Opus. Size: M. Wave: 2.
- Needs: TLS-13 (licence and safety check of a crypto dependency).
- Decisions: 0570, 0571.
- Touches: a new transport file, a new small binary crate for the relay.

**Today.** Players meet on a local network (beacon and browser), by typing an address, or
through the optional Steam crate. Home routers block the second; not every game is on a
store.

**Build.** A small relay and meeting-point program a game maker can run: rooms by join
code, datagram forwarding, rate limits, bounded memory. Clients try a direct path first and
fall back to the relay. Sessions are encrypted and authenticated with an audited
safe-Rust library. Nothing here is a service the project runs.

**Done when.** A one-process test with a simulated address-translating link connects two
peers by code, directly where possible and by relay otherwise; a tampered packet is
dropped; the relay holds 1,000 idle rooms within a stated memory bound.

## NET-5 Dedicated server build

- Status (NET-5): done 2026-12-11, PR 363, level slice, relay pending
- Proof (NET-5): cloud Linux. `cargo test -p engine-cli --test serve_e2e` (3): a `serve` process, two `netplay join` clients over UDP on 127.0.0.1, 600 ticks, equal hashes, exits by itself; SIGTERM stops it cleanly with bounded status lines; bad configs refused. `engine-package --lib server_target_*`. Lean release binary 83.5 MB without audio/xr (not `dist`), idle RSS 43 MB, heap 8 MB on the co-op scene; CI records the final size. CI: `package.yml` builds `server-linux-x64` and runs the packaged server with two clients.
- Unchecked (NET-5): the packaged target on this container (needs zigbuild; CI runs it); Windows `serve` (SIGTERM test is Unix only); the renderer crate is still linked, never started; `relay` waits for NET-4.
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: none.
- Decisions: 0572.
- Touches: `crates/engine-package/src/lib.rs` (targets), `crates/engine-cli/src/lib.rs`
  (a new command).

**Build.** A package target without renderer, audio or window (the lean feature set of
decision 0290) and a `serve` command: hosts a session from a config file (scene, port,
players, relay), logs with bounds, clean shutdown on a signal, a status line as JSON.

**Done when.** The server target builds in CI, runs the co-op example with two test
clients, and exits cleanly; its size and idle memory are recorded.

## NET-6 Replays, ghosts and spectators

- Status (NET-6): done 2026-12-07, PR 272, level slice, OWN-4 pending
- Proof (NET-6): cloud Linux, headless. `cargo test -p engine-agent --test replay_ghost` (6): replay hash round trip and mismatch notes, ghost within 1 mm over 600 ticks, committed track. `-p engine-cli --test replay_packaged`: the binary's `--replay --headless` reaches the recorded hash, exit 1 when edited. `-p engine-net --test session`: a watcher joins late and stays in step 36,000 ticks (10 min) on a 2% loss link. Stability mode `ghost-lap` (216,000 ticks, p99 0.034 ms release).
- Unchecked (NET-6): a replay in a real window (OWN-4); a watcher over real UDP (NET-1's proof); the replay is not a crash folder (SHP-2's stays separate).
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: SHP-2 (the replay bundle format) if it has landed; otherwise define it here.
- Decisions: 0573.
- Touches: `crates/engine-agent/src/replay.rs` (new), `crates/engine-core/src/ghost.rs` (new),
  `crates/engine-net/src/lockstep.rs`, `crates/engine-cli/src/packaged.rs`.

**Why.** Input recordings already reproduce a run exactly. Players want to watch a run
again, race their best lap and watch friends; a maker wants bug reports that replay.

**Build.** A replay file: scene, seed, engine and content versions, input events. Playing
one in the game binary. `GhostTrack`: a component that records one entity's placement per
tick into a bounded file and plays it back on another entity (a race ghost). A lockstep
peer that only watches (no inputs, joins by snapshot).

**Done when.** A recorded proof-game run replays to the same hash from the packaged binary;
a ghost follows a recorded lap within 1 mm; a watching peer stays in step for ten minutes
in `net_simulate`.

## NET-7 Achievements, boards and cloud saves without a store

- Status (NET-7): done 2026-12-14, PR 454, level usable
- Proof (NET-7): `cargo test -p engine-platform --test http` (7 tests, reference server in process: achievements, files, boards, retries 2 then 4, 200 rounds of calls finish inside a 1.5 s stall, full queue drops) and `--features net --test http_net` (3 tests over 127.0.0.1 sockets: time-out retried, no server fails the job only). 4-core cloud container.
- Unchecked (NET-7): a real server of anyone's (only the reference server was used); HTTPS (only plain HTTP on 127.0.0.1 ran); no auth beyond a bearer token.
- Tier: Sonnet. Size: M. Wave: 3.
- Needs: none.
- Decisions: 0574.
- Touches: a new backend beside `crates/engine-platform/src/offline.rs`.

**Build.** A backend that speaks a small documented HTTP interface for achievements,
leaderboards and save files, for games sold outside stores, plus a reference server for
tests. Other stores' libraries are not planned; the traits are the seam for them.

**Done when.** The platform test suite passes against the reference server; failures and
time-outs never block a tick; requests are bounded and retried with back-off.

## NET-8 Desync reports

- Status (NET-8): done 2026-12-09, PR 287, level usable
- Proof (NET-8): `cargo test -p engine-net --test session a_desync_report` (a system planted in one peer: report names tick 76, `Position` /x of entity 1, owner core; bundles under 256 KB), `desync::tests` (round trip, every cut and byte change of a bundle refused, no panic), `--test netplay_e2e desync_bundles` (folder keeps 8, `desync_compare`, read-only refusal). 4-core cloud container.
- Unchecked (NET-8): `netplay --desync-dir` between two builds or machines (OWN-6); runs in one process and on one machine only.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: TLS-5 (`state_diff`).
- Decisions: 0575.
- Touches: `crates/engine-net/src/lockstep.rs`, `crates/engine-agent/src/netplay.rs`.

**Why.** When two peers' hashes differ, the session resyncs, but nobody learns why. A
desync is the hardest bug in a deterministic engine and the report should point at a field.

**Build.** On a mismatch each peer keeps its snapshot of the last agreeing tick and its
inputs since, in a bounded folder. `net_simulate` and a new operation compare two such
bundles with `state_diff` and name the first tick, entity, component and field that differ.

**Done when.** A test plants a non-deterministic system in one peer and the report names
its component and the tick; bundles are bounded in count and size.

## NET-9 Host migration and rejoining

- Status (NET-9): done 2026-12-10, PR 347, level usable
- Proof (NET-9): cloud Linux, debug, one process. `cargo test -p engine-net --test session`: `net_simulate` drops the host at tick 300 of 4 players (60 ms, 5% loss), slot 1 takes over, slots 2 and 3 end on its hash; the host and next in line both leave, slot 2 takes over; a rejoin within 30 s gets slot 1 back, after the grace a new slot. `--test migration`: a peer past the new host is resynced, one behind gets the old frames, held actions resent, 3,000 hostile messages.
- Unchecked (NET-9): real networks and Steam (OWN-6); the Steam lobby hand-over (`set_owner` refuses there); `netplay` CLI has no migration flags.
- Tier: Opus. Size: M. Wave: 2.
- Needs: NET-1.
- Decisions: 0576, 0577.
- Touches: `crates/engine-net/src/lockstep.rs`, lobby code.

**Build.** When the host leaves, the remaining peer with the lowest slot becomes host from
the last confirmed tick; a dropped player may rejoin its slot within a grace time and is
resynced by snapshot.

**Done when.** `net_simulate` drops the host mid-session and the rest finish with equal
hashes; a rejoin within the grace time restores the same slot.

## NET-10 Long replays and a report on demand

- Status (NET-10): done 2026-12-09, PR 286, level usable
- Proof (NET-10): cloud Linux, debug. `cargo test -p engine-agent --test replay_seek` (3): a 216,000-tick recording with a snapshot a minute seeks to tick 215,990 in 2.6 s (limit 10 s) to the pinned hash, from a snapshot or from tick 0 alike; damaged snapshots passed over; bounds thin the oldest first. `--test crash_replay` (9): a report taken at tick 180 replays to its hash, also from the Linux-made `fixtures/report-fuse`; no paths; reports bounded apart from crashes; `engine.reportProblem` and `report_capture`.
- Unchecked (NET-10): the window writing a report from the menu (no window test here); Windows and macOS replays until main's next full run.
- Tier: Sonnet. Size: M. Wave: 2. Escalate if a snapshot would have to skip a module.
- Needs: NET-6 (the replay file), SHP-2.
- Decisions: 0578.
- Touches: `crates/engine-agent/src/session.rs`, the crash report folders in the host
  crate.

**Why.** NET-6 replays a run from its start. A session of many hours needs a way in at
the middle, and a bug that is not a crash needs a report too.

**Build.** A replay keeps a snapshot every set number of ticks (bounded in count and
size, oldest thinned first), so playback can start near any tick and step back. A
`report_capture` operation, script call and menu entry writes, while the game runs, the
folder SHP-2 writes on a crash: the last snapshot, inputs since, versions, pack set and
settings, with no names or absolute paths. `crash_replay` opens both.

**Done when.** A one-hour recorded run seeks to a tick near its end in under a stated
time and reaches the pinned hash; a report captured mid-run replays to the hash of the
tick it was taken at, on another platform's CI; folders stay inside their bounds.

**Later, not planned now.** Voice chat, matchmaking outside stores, anti-cheat, very large
shared worlds.
