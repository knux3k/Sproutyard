# Roadmap: tools for finding out what is wrong (TLS)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0630 to 0654 (spare: 0652 to 0654).

## Area rules

- A tool is an operation first: it works headless, returns JSON and is bounded and paged
  (the cursor of `observe_logs` is the pattern). A window, an overlay or a key comes second
  and calls the same code. A result over 2 KB by default is a bug (AI-2).
- A tool never changes the simulation. Overlays are added to a copy of the frame, as
  `crates/engine-editor/src/overlay.rs` does; a test holds `state_hash` equal with the
  tool on and off.
- Prove a tool on a planted fault: the test plants the bug the tool exists to find and
  checks the tool names it.
- Name operations so they land in the groups an agent already has loaded: the group is the
  name up to the first `_` (`crates/engine-agent/src/mcp.rs`), and the `core` preset
  holds `project`, `scene`, `entity`, `session`, `observe`, `test`.
- The pull request gate stays the fast Linux check (decision 0260). A new job says how many
  minutes it takes; anything heavy runs nightly.
- The editor window and the chat-first window are their own workstream (decisions 0130 to
  0139). Packages here add operations those windows can show; they add no panels. See "The
  editor" at the end.

## TLS-1 A nightly soak that finishes

- Status (TLS-1): done 2026-12-05, PR 202, level usable
- Proof (TLS-1): dispatched run 47520133996 (GitHub runners, Linux and Windows, render runs 18,000 frames): all 12 shards ended in 50 to 80 minutes, join green, 106 runs passed, 32 of 138 rotated out (Windows only; was 69 with 54,000 frames). Run 46880051808 (planted fault: red, issue text printed) proved the alarm. `cargo test -p engine-cli --test stability` 17 pass. Decision 0630. First scheduled night: run 47541949071 (2026-12-05), all 13 jobs green in 80 minutes.
- Unchecked (TLS-1): Windows rotates out about a quarter of the runs each night (software rendering), so a Windows mode runs every night or two; the issue creation by `gh` on a real red night (issue 144 came from an unfinished run before the fixes); the nightly issue stays open after a green night (TLS-16).
- Tier: Sonnet. Size: S. Wave: 0.
- Needs: none.
- Decisions: 0630.
- Touches: `.github/workflows/stability-soak.yml`, `crates/engine-cli/src/stability.rs`,
  `crates/engine-agent/src/stability.rs`, STABILITY.md.

**Today.** The nightly job runs all 44 modes at long length with 3 seeds on two systems
under a 120-minute limit. All 19 scheduled runs so far (2026-11-13 to 2026-12-02) were
cancelled at the limit. `report.json` is written once at the end, so a cancelled run leaves
nothing. The long soak has never produced a result in CI, and nothing said so.

**Build.**
1. `stability` and `stability_run` gain a shard (`--shard 2/6`: modes split in a stable
   order) and a time limit (stop starting new work near the limit, list what was not run as
   `skipped`, report `complete: false`).
2. Write the report after every mode with the crash-safe writer, so a cancelled job still
   uploads what it had.
3. The workflow runs shards in a matrix, each sized to end in under 60 minutes, then one
   job joins the shard reports into a table in the job summary. Modes that did not fit
   rotate by run number so every mode runs long at least once in a stated number of nights.
4. A red or incomplete night must be seen: the joining job fails, and writes the failing
   modes with their reproduce commands to one issue labelled `nightly` (updated, not
   repeated). No machine names in it.

**Done when.** A dispatched run of the whole matrix ends on both systems with every mode
run or listed as rotated out; a fault planted through the suite's `inject` turns the run
red with a report and the issue text (checked by a dry run); STABILITY.md describes shards,
limits and rotation; the next session records the first scheduled result.

## TLS-2 Debug shapes and labelled screenshots

- Status (TLS-2): done 2026-12-10, PR 332, level usable
- Proof (TLS-2): `cargo test -p engine-cli --test debug_draw` (planted collider 3 m off its model found by the `colliders` layer, green wire in the picture and the label naming id 41; all layers on for 600 ticks keep the hash on two scenes; `script` layer and no-op without the observer; labels page; answer with labels under 2 KB; references `examples/reference/debug-nav.png` and `debug-colliders.png`), `cargo test -p engine-core --lib debug`; drift hash unchanged (cloud Linux, software Vulkan).
- Unchecked (TLS-2): no hardware GPU look; `bounds` is the transform box, not the model's size; hull, mesh and terrain colliders show as magenta transform boxes; `contacts` come from the event log (touching pairs, not points); shapes are depth tested, so one inside a solid model is hidden; labels use screen UI text, so a scene with `ScreenUiScale` places them by its scale; `editor_view` takes `debug` and `labels` but shows no layer buttons (editor workstream); `engine.debug.rotation` and capsules are not in the script API. Decisions 0631, 0632.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: FRM-7 merged (same `observe_screenshot` input), AI-3 (the list of visible
  entities). Unlocks: PHY-6, NAV-2 drawing, AI-10.
- Decisions: 0631, 0632.
- Touches: `crates/engine-agent/src/observe.rs`, the editor overlay, the script prelude.
  Collides with: the editor workstream (ask before changing `overlay.rs`).

**Why.** An agent sees a picture but cannot tell which box is entity 41, where a collider
really is, or what path an enemy is following.

**Build.**
1. A presentation-only list of shapes (line, box, sphere, capsule, arrow, text at a world
   point; colour; lifetime in frames) outside the hashed world.
2. Named layers filled by the engine: `colliders`, `triggers`, `contacts`, `joints`,
   `velocity`, `nav`, `lights`, `cameras`, `bounds`, `names`, `ids`, `sounds`. A module adds
   a layer with one registration call, the way draw hooks are registered in
   `crates/engine-core/src/spatial.rs`.
3. Scripts: `engine.debug.line`, `box`, `sphere`, `text`. Write-only, so they cannot change
   state; they do nothing in a release package.
4. `observe_screenshot` and `editor_view` gain `debug: [layers]` and `labels: true` (ids
   drawn at each visible entity, with a returned list of id, name and screen rectangle,
   paged). Labels that would overlap are skipped and counted.
5. Lines are ribbons through the quad draw hooks. FRM-4 needs the same builder: whichever
   lands first puts it in the render crate as one shared function.

**Done when.** Reference images of a playground scene with `colliders` and with `nav`;
hashes equal with every layer on for 600 ticks; default output under 2 KB; skills
`sproutyard-inspect-scene` and `sproutyard-test-game` name it.

## TLS-3 Profiles as data

- Status (TLS-3): done 2026-12-09, PR 292, level usable, OWN-1 pending
- Proof (TLS-3): `cargo test -p engine-core --lib profile` (planted slow system named first, hashes equal on and off, ring and hitches bounded, trace parses), `-p engine-agent --test profile --test output_budget` (planted slow script first; answers under 2 KB); drift hash unchanged; release `profile::cost`: about 10 ns per system off, 37 ns on (cloud Linux, 4 cores). Decisions 0633, 0634.
- Unchecked (TLS-3): systems are named `module:stage#n`, not by function (bevy `debug` off); on adds about 2 us a tick, under 3% only for ticks over about 70 us; overlay and frame hitches not seen on a screen (OWN-1); `render_passes` needs a device with timestamp queries.
- Tier: Sonnet. Size: M. Wave: 1. Escalate if per-system times need a new dependency.
- Needs: SCR-3 for script times (optional).
- Decisions: 0633, 0634.
- Touches: `crates/engine-core/src/sim.rs`, `crates/engine-agent/src/observe.rs`,
  `crates/engine-agent/src/perf_suite.rs`.

**Today.** `observe_stats` gives average, worst and last step time; `perf_suite` gives
percentiles per case; `crates/engine-render/src/pass_timer.rs` times render passes;
`crates/engine-host/src/alloc.rs` counts allocations. Nothing says which system or which
script made tick 9,412 slow.

**Build.**
1. Time per stage and per system in a bounded ring, off unless a session asks (one branch
   when off). If per-system times cannot be had cleanly, per stage plus per-module counters
   is acceptable: say which in the decision.
2. `observe_profile`: for a tick range, the top systems, the worst ticks with what was slow
   in each, allocations per tick, script and physics shares, render passes.
3. Hitch capture: when a tick or frame passes a multiple of its budget, keep its breakdown
   in a bounded list.
4. A trace file in the common trace-event JSON format for people (`--trace` on `run` and
   `bench`), bounded in size.
5. A small overlay for development builds: frame time graph, tick time, draw calls, memory.

**Done when.** A planted slow system in a test module is named first; cost with profiling
off is within the noise of `perf_suite`, and under 3% when on; the trace file passes a
format test; `sproutyard-find-slowdown` uses it.

## TLS-4 "Why" diagnostics

- Status (TLS-4): done 2026-12-06, PR 241, level usable
- Proof (TLS-4): `cargo test -p engine-agent --test lint_ops --test explain --test output_budget` (cloud Linux, debug): each of 15 lint fixtures raises exactly its code, a quiet scene none; `observe_explain` names 16 planted causes, answers under 2 KB, a session's hash unchanged. `project_validate` on the 8 proof and starter games: only Ember Run's older `physics.character_cuboid`. Decisions 0635, 0636.
- Unchecked (TLS-4): script imports are not followed for actions and `find` names; file models count as 5 m across for camera views; `speed` only on bodies with `Velocity`; not used by a real agent client yet (OWN-4).
- Tier: Opus. Size: M. Wave: 1.
- Needs: WLD-1 merged (it creates the lint file). SCR-4 adds the script check when it lands.
- Decisions: 0635, 0636.
- Touches: the lint file in the agent crate, `crates/engine-agent/src/observe.rs`,
  `crates/engine-agent/src/project.rs`.

**Why.** Most of an agent's lost turns are "I added it and nothing shows, moves, collides
or sounds". The engine knows why and stays silent. Answering as data is where an AI-first
engine can beat one built for hands: no searching, no guessing.

**Build.**
1. Scene lints returned by `scene_validate` and `project_validate` as warnings with stable
   codes, a pointer and a fix: no camera; a camera that sees nothing at tick 0; a model
   file with no meshes; a lit 3D scene with no light; a dynamic body with no collider;
   collision layers that can never meet; a non-uniform scale on a ball collider; a body
   that starts inside a static collider; an action a script reads that no input map binds;
   a UI node of zero size or off the screen; a sound or script file that is missing; two
   entities sharing a name that a script looks up; very large coordinates. Each check is a
   pure function over the scene with a cost limit, and reports at most a few entities per
   code with a count of the rest.
2. `observe_explain`: for an entity and a question (`visible`, `moving`, `colliding`,
   `audible`, `clickable`, `animating`) return the chain of facts that decide it, each with
   its value, the first failing one as `cause`, and a `fix`.

**Done when.** One fixture scene per check raises exactly that code (a table test); the
proof games and both starters raise none, or each warning is fixed or recorded;
`observe_explain` names the planted cause in ten planted faults; outputs stay under 2 KB;
skills `sproutyard-build-scene` and `sproutyard-inspect-scene` point at both.

## TLS-5 State diff and finding the first different tick

- Status (TLS-5): done 2026-12-02, PR 135, level usable
- Proof (TLS-5): `cargo test -p engine-agent --test state_diff` (4 pass, cloud Linux, debug): a module folding a hash map's order into `Bag.acc` is found at tick 6 with component `Bag`, field `/acc`, owner `hashbag`; two 10,000-entity scenes diff in about 130 ms (limit 2 s); a session started from is left unchanged. Core unit tests for order and counts. Decision 0637.
- Unchecked (TLS-5): `state_bisect` of two builds or thread counts (one process runs both runs; compare saved slots with `state_diff` across builds); the check against NET-8 and SHP-2 bundles (those packages are not on main).
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none. Unlocks: NET-8, SHP-2 reports, TLS-12.
- Decisions: 0637.
- Touches: `crates/engine-core/src/sim.rs`, `crates/engine-agent/src/session.rs`.

**Today.** Two different `state_hash` values say only that something differs.

**Build.**
1. `state_diff`: two snapshots (session snapshots, save files or the bundles of SHP-2 and
   NET-8) give the first differences as entity, component, field and both values, in a
   stable order, with counts per component.
2. A hash per component type on request, so a diff starts from the types that differ.
3. `state_bisect`: two runs that should agree (before and after a restore, two builds, two
   thread counts) are searched by tick with snapshots until the first different tick is
   found; the result is the diff at that tick and the module that owns the component.

**Done when.** A test module that iterates a hash map is found, with the tick and the
component named; two 10,000-entity snapshots diff within a stated time; the "a state hash
differs" part of `sproutyard-test-game` uses it.

## TLS-6 Development console

- Status (TLS-6): open
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: INP-3 (text entry), UI-3, CORE-1, CORE-6.
- Decisions: 0638.
- Touches: the windowed player, the script prelude.

**Build.** A drop-down console in development builds: run an operation against the live
session, read and set resources, pause and change speed, move the player, spawn a prefab,
switch debug layers. A game adds commands from a script (`engine.command`). What is typed
arrives as recorded input, so a recording with console use replays. Release packages leave
it out unless a variant opts in (SHP-6).

**Done when.** A scripted session opens it, runs three commands and replays to the same
hash; a release package holds no console (checked on its feature list).

## TLS-7 Automatic playtests

- Status (TLS-7): done 2026-12-09, PR 279, level usable
- Proof (TLS-7): `cargo test -p engine-cli --test playtest` (cloud Linux, debug): walled-in pickup at 6,-1 and one-way pit at 3,-2 named by explorer and random, bot script and explorer reach the exit, two calls equal. Release `--ignored`: made maze and platformer won by the explorer 3 of 3 seeds without the autopilot, the replayed autopilot every seed (188 s). Decisions 0639-0641.
- Unchecked (TLS-7): Windows; games outside the starter beyond the fixture; explorer cost on large scenes (a save is about 16 ms on a starter platformer).
- Tier: Opus. Size: L. Wave: 2.
- Needs: NAV-1; AI-6 for goals in templates.
- Decisions: 0639, 0640, 0641.
- Touches: `crates/engine-agent/src/scenario.rs`, a new file, `crates/engine-starter/src/`.

**Why.** "Can it be won, where do players get stuck, is level 3 too hard" is what a person
learns by playing. The starter already proves its two templates winnable with an autopilot
(decision 0150). Every game should get numbers like that.

**Build.**
1. A goal in a test file: the win and lose conditions (a resource value or an event) and
   the actions a player has.
2. Players: random input; a bot written as a script that reads state and writes actions; a
   general explorer that seeks places and states it has not seen.
3. `playtest_run` (group `playtest`, decision 0639): seeds times players, giving win rate, time to win, where deaths happen,
   places where nothing new is reached for a while, pickups never reached, states where no
   action changes anything, and one heat-map image. Bounded by ticks and by time; the same
   seed gives the same report.

**Done when.** Both starter games are won as their autopilots win them; a planted
unreachable pickup and a planted dead end are reported with positions; two runs give equal
reports; a skill explains the goal file.

## TLS-8 Hostile input: property tests and fuzzing

- Status (TLS-8): done 2026-12-13, PR 0, level usable
- Proof (TLS-8): `cargo test -p <crate> --test hostile` for engine-core, -save, -input, -net, -assets, -script, -jobs-ts, -agent (cloud Linux, debug): 10,000 cases per reader in seconds; the planted off-by-one is found; the run found 5 gltf panics and a lockstep client overflow, fixed, with fixtures and a regression test. Nightly `hostile-input.yml`. Decision 0642.
- Unchecked (TLS-8): model readers beyond glb/png/hdr/crowd (sound, font, rig), operations that run programs or generate, the nightly run itself, a coverage-guided fuzzer (owner), per-allocation memory bounds.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: TLS-13 if a development dependency is added.
- Decisions: 0642.
- Touches: test folders of the core, save, input, script, assets, net and agent crates.

**Build.** For every reader of outside bytes (scenes, saves, recordings, input maps, the
script stripper, the job compiler's front end, model, image and sound loaders, network
frames, operation input): never panic, stay inside stated memory and time, and round-trip
where there is a writer. Prefer property tests and a seeded mutation loop in safe Rust:
they run under `cargo test`, and a failure is a seed. A coverage-guided fuzzer finds deeper
bugs but its harness is `unsafe` glue: bring it to the owner ([owner.md](owner.md)) instead
of adding it. Every failure found becomes a fixture.

**Done when.** Each reader has a target that runs 10,000 cases in the gate within a stated
time and longer at night; a planted off-by-one in a test decoder is found; everything found
on the way is fixed or listed with its seed.

## TLS-9 Old files keep loading

- Status (TLS-9): done 2026-12-03, PR 172, level usable
- Proof (TLS-9): `cargo test -p engine-cli --test frozen_formats` (8 pass, cloud Linux, debug): 33 fixtures, one per format constant (perf report exempt), pinned by SHA-256; a planted edit and a planted new constant fail; scene, prefab, test, project, input, save, settings, recipe, provenance load; two runs keep their hashes. Decision 0643.
- Unchecked (TLS-9): brief, interview, material, importer prefab, pool, import and bench files are fixtures with a format check only (no reader run); deleting a fixture with its manifest row passes.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none. Unlocks: DOC-2.
- Decisions: 0643.
- Touches: a new fixtures folder under `crates/engine-cli/tests/`.

**Build.** Frozen fixtures for every `format` the engine reads (scene, save, recording,
input map, test, package manifest, recipes): one per version, with pinned hashes after a
fixed run. A manifest of their SHA-256 values makes them append-only: a format change adds
a fixture and a migration and never edits an old one.

**Done when.** Every format constant found in the code has a fixture; editing a fixture
fails the manifest test; DOC-1 names the folder as the proof of its promise.

## TLS-10 Do the tests notice?

- Status (TLS-10): done 2026-12-11, PR 365, level usable, core net input nav first run pending
- Proof (TLS-10): `cargo mutants -p engine-save` (cloud Linux, debug): 419 mutants, 241 caught, 121 missed; 8 new tests kill 37; the rest justified in decision 0644. Workflow `mutation.yml`.
- Unchecked (TLS-10): the workflow on GitHub; first numbers for core, net, input, nav.
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: none.
- Decisions: 0644.
- Touches: a nightly workflow, `docs/ai/proofs/agent.md`.

**Build.** A weekly mutation run (a tool installed in CI only) over the pure crates: core,
save, net, input, nav. Mutants that survive are places where a wrong engine would still
pass. Triage the list into tests.

**Done when.** The first report is recorded as numbers; twenty survivors are killed by new
tests or justified in one line each.

## TLS-11 Performance history

- Status (TLS-11): done 2026-12-10, PR 304, level usable, CI run pending
- Proof (TLS-11): `cargo test -p engine-agent --lib perf_history` (6 pass: planted 20% step named with case and commit range, noise alone flags nothing, count of 2% flagged, drift named, classes apart, bound 200) and `cargo test -p engine-cli --test perf_suite` (3 pass); ten equal full runs, release, 4-core cloud Linux: noise floor in PERFORMANCE.md; on those real runs 30 equal points flagged 1 false step (a threaded case) and with 4 points 20% higher on `sim/spawner` only that case was named, range `good0029x..badd0000x`. Decision 0645.
- Unchecked (TLS-11): the CI step and the push to `perf-history` on a runner (needs a merge to main); GitHub runners' noise floor; render cases not in the history (software GPU).
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0645.
- Touches: the budgets job in `.github/workflows/ci.yml`, `crates/engine-agent/src/perf_suite.rs`.

**Today.** CI holds fixed budgets and `perf_compare` compares two reports by hand. A slow
2% a week passes every budget until it does not.

**Build.** On main, keep each `perf_suite` report as an artifact and compare it with the
previous one from the same class of runner; print what moved beyond the noise in the job
summary. Keep a bounded history (the last 200 points per case) outside main's tree.
`perf_history` reads it and names the commit range where a case moved. Shared runners are
noisy: measure the noise with ten equal runs first and use counts that do not depend on
the machine (allocations, draw calls, instructions where available) beside times.

**Done when.** A planted 20% slowdown on a test branch is flagged with its case; the noise
floor is recorded in PERFORMANCE.md; the history stays inside its bound.

## TLS-12 Determinism on every axis

- Status (TLS-12): done 2026-12-06, PR 217, level usable
- Proof (TLS-12): `cargo test -p engine-cli --test determinism` (4 pass, cloud Linux): tree clean; planted `.sin()` named by file, line 7, token; trace ends on the drift hash; a planted divergence at tick 137 is named exactly (every tick), as 130..140 (every 10), then tick 140 with entity, `Position`, `/x` after `explain`. Whole set locally: 26 runs, 260,000 ticks, debug, 16 min; Matrix run 47622293408 (GitHub runners): 5 axes x 26 runs all equal to the x86-64 release build, digest e85b6351ad8f2042; debug axis 31 min. Decisions 0646, 0647.
- Unchecked (TLS-12): the scheduled start and a red night on a runner; the source check is lexical (it does not see platform math inside other crates; the matrix does).
- Tier: Opus. Size: M. Wave: 1.
- Needs: TLS-5 (to explain a mismatch). Unlocks: NET-2, PLT-2.
- Decisions: 0646, 0647.
- Touches: `.github/workflows/determinism.yml` (new; the heavy matrix stays out of `ci.yml`
  and `package.yml`), `determinism/`, `crates/engine-agent/src/determinism.rs`,
  `crates/engine-cli/tests/determinism.rs`, ARCHITECTURE.md.

**Today.** Tests pin hashes, so x86-64 Linux, x86-64 Windows and ARM64 Linux agree on the
short runs they share. Not held by any test: long runs, debug against release against the
distribution profile, one job thread against many, CPUs with and without fused multiply-add.
The forbidden list in ARCHITECTURE.md ("Determinism") is checked by review only.

**Build.**
1. A hash set (the drift scene, the proof games' recordings, physics, navigation,
   animation, script and job examples for 10,000 ticks) run across the axes above, with one
   job that compares every result.
2. A source check for the forbidden list in simulation crates: wall clock, hash-map
   iteration, platform float functions, unseeded randomness. An allow list with reasons,
   as the `unsafe` list has.
3. A table in ARCHITECTURE.md of what is promised (same build, any supported machine, any
   thread count: same hashes) and what is not (different engine versions).

**Done when.** The matrix is green; a planted `sin` from the standard library in a test
system fails the source check; a mismatch report names the first different tick through
`state_bisect`.

## TLS-13 Dependencies: licences and advisories

- Status (TLS-13): done 2026-12-02, PR 149, level usable
- Proof (TLS-13): `cargo test -p engine-cli --test dependency_licenses` (4 pass, cloud Linux): today's tree passes; MPL-2.0 exceptions (symphonia, triple_buffer) explained and checked as used; a planted GPL crate, a blank licence and a GPL side under AND fail. `cargo audit` 0.23.0 run by hand: 8 wasmtime advisories, fixed by 48.0.8 -> 48.0.10; now 0 vulnerabilities, 30 notices. Decision 0648. Scheduled runs: 2026-12-04 green; 2026-12-05 red on wasmtime advisories with a comment on the nightly issue (run 47538900380), fixed by PR 213.
- Unchecked (TLS-13): a finding with no nightly issue open would open one under the soak's title (TLS-16); heapless unsound notices (no direct use).
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none. Unlocks: AST-6, AUD-6, NET-4.
- Decisions: 0648.
- Touches: a test beside `crates/engine-cli/tests/repo_hygiene.rs`, a nightly job,
  CODE-RULES.md.

**Today.** `crates/engine-package/src/licenses.rs` lists every linked crate's licence
for a package. Nothing refuses a licence the project cannot ship, and nothing watches for
security advisories.

**Build.** A test without network that reads `cargo metadata` and fails on a licence
outside an allow list (exceptions listed with reasons); a nightly job that checks the
advisory database with a tool installed in CI only; a short rule in CODE-RULES.md for
adding a dependency: licence, `unsafe` inside it, upkeep, build time, features off by
default.

**Done when.** Today's tree passes with every exception explained; a planted dependency
with a refused licence fails; the nightly job reports to the same `nightly` issue as TLS-1.

## TLS-14 Script typings checked in the pull request gate

- Status (TLS-14): done 2026-12-02, PR 165, level usable
- Proof (TLS-14): `cargo test -p engine-script --test typings_check` (with `tsc` 5.9.3 and 6.0.2): the scripts of all games, the examples, the starter templates and one sample per `engine` call, entity member, job call and hook pass `--strict`; a planted wrong parameter type fails; no typings fault found. Gate cost: an npm install plus about 1 s. Linux cloud machine. Packages checked: SCR-1, CORE-2, CORE-3, CORE-4, AUD-3 typings among all.
- Unchecked (TLS-14): the job's own install step (first seen on this pull request's run).
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0649.
- Touches: the Linux job in `.github/workflows/ci.yml`, the tests that call `tsc`
  (`skeletons_type_check_with_tsc` in `crates/engine-port/tests/port.rs` is the
  pattern), a new test beside the script tests.

**Why.** The generated typings (`docs/ai/reference/sproutyard.d.ts`) are how an agent learns
the script API. The tests that type-check against them skip where `tsc` is missing, and it
is missing in CI, so SCR-1, CORE-3 and CORE-4 landed with the `tsc` check of their
typings unchecked. A wrong typing misleads every script written after it (first plan refresh,
decision 0331).

**Build.**
1. The Linux pull request job installs one pinned TypeScript version, named in one place.
   It is a tool of the job only: nothing shipped depends on it.
2. An environment variable set in that job turns a missing or unusable `tsc` into a failure
   of those tests; without it they skip as today.
3. A test type-checks with `--strict` against the generated typings: the scripts of the six
   proof games, the script examples, and one sample for each `engine` call and entity
   method (SCR-1's calls, `spawnPrefab` and an import among them).
4. Fix what it finds in the typings generator, never in a sample.
5. The test reads files from every area, so add it to "Right before merging" in the skill
   `engine-finish-change`; it runs there where `tsc` is present.

**Done when.** The gate runs the type checks and says what they add to its time; a planted
wrong parameter type in the typings fails the job; your proof line names the packages whose
typings are now checked.

## TLS-15 Commit messages are checked

- Status (TLS-15): done 2026-12-02, PR 158, level usable
- Proof (TLS-15): `cargo test -p engine-cli --test commit_messages`: planted commits (session link, address, longer credit) each fail naming the commit, a clean one passes, merges and commits before the cutoff are skipped; the hook refuses the same messages (run by hand). Job adds a full clone, a few seconds. Linux cloud machine.
- Unchecked (TLS-15): the pull request job's fetch of full history (first seen on this pull request's own run).
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0650.
- Touches: a new test beside `crates/engine-cli/tests/repo_hygiene.rs`,
  `docs/ai/forbidden-patterns.txt`, the history depth of the pull request job in
  `.github/workflows/ci.yml`, a new `commit-msg` hook in a tracked folder, the skill
  `engine-finish-change`.

**Why.** RULES.md rule 9 (decision 0016) wants commit messages without names, addresses or
links, and the AI credit as the plain trailer and nothing more. The hygiene test reads
files only. On the first day of parallel packages 26 of the 61 commits that reached main
(merge commits aside) carried a session link, a model name or an address, and a message
cannot be corrected once it is on main (decision 0331).

**Build.**
1. One check, used twice. It reads commit messages and fails on a forbidden pattern, on any
   address, on a link to a chat or a session, on a `Co-Authored-By` line that is not exactly
   `Co-Authored-By: Claude`, and on any other trailer that names a session or a model. It
   names the commit and the line.
2. A test runs it over the commits of the branch that are not on main, merges from main left
   out; the pull request job fetches the history that needs. Commits made before this
   package landed are not judged (by committer date), so an open branch is not failed by
   what it already holds.
3. A `commit-msg` hook runs the same check on one message. "Checks" in the skill
   `engine-finish-change` gains the one line that turns the hook on.
4. The failure text gives the remedy: do not rewrite a pushed branch. Start a new branch
   from main, bring the work over as one commit with a clean message, open a new pull
   request under the same title, and close the old one with a line that names the new one.

**Done when.** Planted commits with a session link, with an address, and with a longer
`Co-Authored-By` line each fail with the commit named; a clean branch passes; the hook
refuses the same three messages; the time the job gains is stated.

**Not in this package.** The messages already on main: the clean-up of 2026-12-03
rewrote them (DOC-7, decision 0702).

## The editor

Not packages here. The editor view (`sproutyard edit`, decision 0130) and the chat-first
window (decision 0131, in review when this was written) belong to their own workstream.
This roadmap serves them through operations they can show without new engine code:
prefab status (CORE-4), layout preview (UI-2, UI-5), animation graph state (ANI-2), tile
painting (TWO-1), timeline shots (ANI-7), debug layers and labels (TLS-2), profiles
(TLS-3), explanations (TLS-4), asset list (AST-7). A package that changes the window loop
or `overlay.rs` checks that workstream's open pull requests first.

## TLS-16 Nightly alarms that clear and name themselves

- Status (TLS-16): done 2026-12-06, PR 228, level usable, real night pending
- Proof (TLS-16): dispatched dry runs on the branch (GitHub runners): audit run 47648801147 and soak run 47648798992 (`plant_fault`, mode filter) printed the title, red text and closing line and touched no issue; both YAML files parse. Decision 0651.
- Unchecked (TLS-16): a real scheduled night (close of issue 144, the stale notice with a real old run) is read after 2026-12-07 07:17 UTC; the dry run's shards all failed on the mode filter, so its red text is the missing-reports one.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: TLS-1, TLS-13.
- Decisions: 0651.
- Touches: `.github/workflows/stability-soak.yml`, `.github/workflows/dependency-audit.yml`.

**Why.** The first scheduled nights showed three faults in the alarm (second plan refresh,
decision 0332). The soak was green on 2026-12-05 and the nightly issue from an earlier red
night is still open: nothing closes it. The audit, finding advisories with no issue open,
would open one titled "Nightly soak is red". And TLS-1's record says the host skipped the
scheduled start on two days, which nobody was told.

**Build.** A green night closes the nightly issue with one line that names the run. Each
job opens an issue under its own title. Each job says in its summary, and in the issue
when one is open, when the other's newest scheduled run is older than 36 hours.

**Done when.** Dry runs (the pattern is `plant_fault`) print the closing line, the title and
the stale notice and touch no issue; one real night is read and recorded in the proof line.

**Later, not planned now.** A step-through script debugger, record and rewind of a live
session in the window, remote inspection of a packaged game on another device.
