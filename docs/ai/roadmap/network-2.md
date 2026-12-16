# Roadmap: networking, second page: server-authoritative play (NET)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Written 2026-12-16 by NET-3, whose design record is decision 0569
(`docs/decisions/0569-server-authoritative-play.md`): read its section for your package
before you start. These packages wait for the next plan refresh to place them in a lane.
Decision numbers: NET-11 and NET-12 take the area's last spares (0583, 0584); the others
take the next free number from 0705 up, named on their `Decision numbers` line, until a
refresh lends them a block.

## Area rules

The rules of [network.md](network.md) apply, and:

- The server's simulation never reads latency, peers or addresses. Latency enters only as the
  recorded action `p<slot>.net.view_lag` (decision 0569, section 6); relevance, priority and
  encoding run outside the tick and write nothing into the world.
- The server's run replays to its hash with the existing replay tools. A guest's view is
  checked by numbers (how far a proxy or a prediction was from the server's state at the same
  tick, within the quantisation step), never by comparing hashes.
- Budgets are part of the design: the byte budgets of decision 0569, section 8, and the CPU
  budgets there, each measured in `engine_budgets` (release) before the package lands.
- One crate file per concern beside `hosted.rs`: `fields.rs`, `authority.rs`,
  `authority_sim.rs`, `view.rs`, `predict.rs`. Hot core files get one call, never the code.

## NET-11 Field codec for replication

- Status (NET-11): done 2026-12-16, PR 481, level slice
- Proof (NET-11): cloud Linux, 4 cores. `engine-agent --test replication_fields`: all 226 types of the example and kit scenes with every module (32,717 values) whole, unchanged in 1 byte, against another value; `GameData`. `engine-net --test hostile`: 100,000 cases, no panic. `--release -p engine-cli --test engine_budgets replication_field_budgets -- --ignored`: 1,000 moving `Transform`s 0.08-0.11 ms, 11.6 bytes each. `fields::tests`: every kind, steps, every limit, codes. Decision 0583.
- Unchecked (NET-11): bytes from a real network (comes with NET-12); Windows and wasm (`usize` is 32 bits there) timings.
- Tier: Opus. Size: M. Wave: 3.
- Needs: none.
- Decisions: 0583.
- Touches: `crates/engine-net/src/fields.rs` and `wire.rs`, a fuzz target beside TLS-8's.

**Why.** Replication sends component values many times a second. The scene text is JSON and
far too large; per-type hand-written codecs would need code for every game type.

**Build.** Encoding of any registered component or resource value through the type registry
into compact bytes, and its decoder: a change mask per field against a baseline value,
integers as zig-zag variable-length differences, floats as the XOR of their bits, text and
lists with length limits, `Transform` quantised as decision 0569 section 3 says, and a
game's own step for its float fields. The replication list (type names, optional steps) as a
small validated config with stable error codes.

**Done when.** Every component type used by the proof scenes and examples round-trips
exactly (or within its step), whole and against a baseline; a delta of an unchanged value is
at most one byte per component; 1,000 moving `Transform`s encode in at most 0.15 ms (release)
and average at most 15 bytes each; 100,000 hostile inputs never panic and every limit is
tested.

## NET-12 Authority session: server, proxies, snapshots within a budget

- Status (NET-12): open
- Tier: Opus. Size: L. Wave: 3.
- Needs: NET-11, NET-1.
- Decisions: 0584.
- Touches: new files `authority.rs` and `authority_sim.rs` in `crates/engine-net/src/`, a new core
  file for the `NetProxy` marker and one filter line in each module that moves entities
  (scripts, physics, navigation, paths, timelines, built-in movers), `simulate.rs`.

**Build.** `AuthorityServer` and `AuthorityGuest` over `HostedHost` / `HostedGuest`
(decision 0569, sections 1 to 3): `Replicate` and `NetOwner`, relevance over a 32 m grid,
entering and leaving on the reliable channel, snapshots against acknowledged baselines with
the priority order inside the byte budget, input as changes with repeats and clamping, the
derived `NetProxy` marker on a guest, single-player as a server with no guests. Guests draw
the newest snapshot as it arrives (NET-13 adds the delay). `net_simulate` gains mode
`authority` and reports bytes per guest per second, entities per snapshot, the longest wait
and late inputs.

**Done when.** Four guests at 120 ms and 5% loss for ten minutes: at every snapshot tick
each guest's replicated values of every relevant entity equal the server's within the steps;
no guest exceeds its budget; an entity outside every radius is never sent; a type not on the
list never leaves the server; a guest joining at minute five catches up within one second;
the server's recording replays to its hash; 10,000 hostile packets change nothing; the CPU
budgets for relevance and encoding hold.

## NET-13 Remote entities drawn in the past

- Status (NET-13): open
- Tier: Opus. Size: M. Wave: 3.
- Needs: NET-12, FRM-1.
- Decision numbers: next free from 0705.
- Touches: a new file `view.rs` in `crates/engine-net/src/`, the smooth-motion cache of decision 0410
  (one call).

**Build.** Snapshot buffers per proxy, drawn time = server time minus the interpolation
delay (decision 0569, section 5), blending, at most 100 ms of extrapolation then holding,
teleports not blended, proxies placed in the guest's view simulation at the drawn time, and
server events played at their tick of the drawn time.

**Done when.** A proxy moving on a known path at constant speed, sent at 20 snapshots a
second over 80 ms with 30 ms jitter and 5% loss, is drawn within 2 cm of the path on 99% of
frames at 144 frames a second, with no frame where it stands still while it moves; a
teleport is never blended; a sound event plays once, at its tick; a drawn frame of 1,000
proxies costs at most 0.5 ms more (release).

## NET-14 Predicting the local character

- Status (NET-14): open
- Tier: Opus. Size: L. Wave: 3. Escalate if the narrow re-run needs a field on an existing
  component or a change to the character controller's result.
- Needs: NET-13.
- Decision numbers: next free from 0705.
- Touches: a new file `predict.rs` in `crates/engine-net/src/`, a new core file for the prediction
  step with one call in `sim.rs`, the character controller (a query-only move), script
  module warnings.

**Build.** Decision 0569, section 4: running ahead with time sync, `NetPredict`, copies of
predicted entities per tick, comparison with the server's state, the narrow re-run, smoothed
corrections through the smooth-motion cache, predicted spawns with keys, `EffectFeed` in
predicted mode, warnings for predicted scripts that write to other entities.

**Done when.** At 150 ms round trip and 2% loss a press moves the local character on the
next tick; over ten minutes of walking and jumping on still ground no correction exceeds the
quantisation step; a push the guest could not predict is corrected without a drawn jump above
the snap distance; a predicted shot is replaced by the server's with one sound, and an
unconfirmed one is removed; re-running 12 ticks for one character costs at most 1 ms
(release).

## NET-15 Hits that allow for delay

- Status (NET-15): open
- Tier: Opus. Size: M. Wave: 3.
- Needs: NET-14.
- Decision numbers: next free from 0705.
- Touches: a new file in `crates/engine-physics/src/` (the history and the query), the
  script physics API, the session's input (`net.view_lag`).

**Build.** Decision 0569, section 6: `LagCompensated`, the bounded collider history,
`p<slot>.net.view_lag` sent with each tick's input and clamped by the server,
`raycastAsSeenBy` and a sphere cast for scripts and Rust.

**Done when.** At 200 ms round trip a guest firing at a strafing target as drawn hits on the
server on at least 99% of the shots that hit on its screen; a lag above `max_rewind` is
clamped; a replay of the server reproduces every hit; with `view_lag` 0 the query equals
`raycast`; the state hash of a scene with `LagCompensated` but no query is the same as
without; the history of 64 entities over 30 ticks stays under a stated size.

## NET-16 An online arena

- Status (NET-16): open
- Tier: Sonnet. Size: M. Wave: 3.
- Needs: NET-15, NET-5.
- Decision numbers: next free from 0705.
- Touches: a new example scene, `crates/engine-cli/src/lib.rs` (`serve` and `netplay` modes),
  a page of the skill `sproutyard-multiplayer`, the stability suite file.

**Build.** A small arena example for two to eight players with scripts that read only
`p<slot>.<action>`; `serve` and `netplay` gain the authority mode and its budgets in the
config; a skill page `authority.md`; a stability mode for the arena. The online battle arena
kit (kits-2.md) can start after this.

**Done when.** A `serve` process and three `netplay` clients over UDP on 127.0.0.1 with
conditioned links (150 ms, 5% loss) play ten minutes; the server's replay reaches its hash;
each client reports its bytes, corrections and hits within the budgets; the same arena runs
single-player with the same scripts.
