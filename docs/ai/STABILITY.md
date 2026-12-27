# Stability

Every game mode the engine supports has a stability mode: a long, seeded, replayable run that
must not crash, hang, lose determinism, miss its time budget or grow its memory. Decision 0031.

## Rule

A change that adds a game mode, an example scene or a proof scene adds a mode to
`stability/suite.json` in the same change (or an `exempt` entry with a reason). The test
`every_scene_has_a_stability_mode` in `crates/engine-cli/tests/stability.rs` fails otherwise:
it finds every `*.scene.json` outside `crates/`, `spikes/`, `docs/` and `target/`.

## What one mode run checks

| Check | Failure kind | How |
| --- | --- | --- |
| No panic | `panic` | the run is on its own thread; a panic hook keeps the message and backtrace |
| No hang | `hang` | no finished tick for `hang_s` (default 20 s); the first tick (load, setup, first frame's pipelines) may take up to 120 s (decision 0745) |
| Deterministic | `nondeterminism` | a second run with the same scene, seed and input gives the same state hash |
| Snapshots work | `snapshot` | restore the snapshot taken halfway, run to the end, same hash |
| Time budget | `budget` | p99 tick (`tick_budget_ms`) and p99 frame (`frame_budget_ms`) x budget scale; release builds only (debug timings mean nothing); frame budgets only on a hardware GPU (a software rasterizer such as lavapipe or WARP draws on the CPU, decision 0023), shown as `frame_budget_checked`; with `timing_runs` N (1 to 9) the run is played N times and each tick's fastest time is judged (decision 0900) |
| Timing runs agree | `timing_runs_differ` | with `timing_runs` above 1, every run ends at the first run's state hash |
| Memory steady | `memory` | growth after warm-up (first fifth of the run) at most `memory_growth_mib` (default 32); counted heap when the binary installs `engine_host::alloc::Counting` (the `sproutyard` binary does), else resident size (decision 0069) |
| Scripts healthy | `script_error` | no `script_error` events unless `allow_script_errors` |
| Loads and operations | `error` | load errors, setup operations and agent operations must succeed |

Input: `random_input` presses every device input of the scene's action map from a seeded
generator (about one change every six ticks; keys toggle, axes in steps of 0.1); `input` adds a
scripted file. The generator is separate from the simulation RNG.

`timing_runs` (decision 0900) is for noisy machines: each run starts from a fresh load with the
same seed and input, and for each tick the lowest time over the runs counts, since load from
elsewhere only adds time while the game's own slowness repeats on the same tick. Only when
budgets are checked. That minimum hides a stall that does not repeat on the same tick (disk,
thread): the result's `timing_runs` lists each run's p50, p99 and max, not judged.

## Kinds of modes

| Kind | What runs |
| --- | --- |
| `sim` | headless ticks (servers, batch runs, the simulation side of every game) |
| `render` | one tick plus one offscreen frame per step: the windowed game loop without the window (models first seen mid-run decode in the background, decision 0068); skipped without a GPU unless `SPROUTYARD_REQUIRE_GPU=1` |
| `agent` | a live session driven through the operation table (step with input, query, stats, events, create and delete entities, snapshot, restore), as the CLI and MCP server run it |

`views: 2` renders both eyes of an emulated headset every frame (`Offscreen::render_eyes`, 64 mm
apart, decision 0025). A mode with `setup` runs operations first, for example
`perf_factory_scene` to generate a factory scene under `target/stability/`. A game or example
keeps modes that need its own module in its own suite file, run with its own binary: the factory
example's `examples/factory/stability.json` runs as
`factory-bench stability --suite examples/factory/stability.json` (decision 0290).

## Current suite (`stability/suite.json`)

core-headless, physics-3d, physics-2d, scripted, scripted-spawning, prefab-spawning, kit-cameras, kit-car, kit-car-bot, kit-car-crowd, kit-checkpoints, kit-daynight, kit-daynight-crowd, kit-daynight-jump, kit-enemies, kit-enemies-crowd, kit-grid, kit-grid-crowd, kit-health, kit-mechanisms, kit-mechanisms-two, kit-menus, kit-pickups, kit-quests, kit-scoreboard, kit-spawners, kit-topdown, kit-weapons, kit-weapons-crowd, kit-workers, kit-workers-crowd, kit-workers-out,
inactive-toggle, time-control, slow-systems, render-3d, render-3d-play,
render-3d-looks (stereo), render-2d, render-2d-play, render-ui, animation (skinning), vr-headset (stereo), hands-throw (decision 0517), hand-gestures (decision 0609), job-swarm and job-swarm-render (job TypeScript from scene
data and scripts, decision 0070), a headless and a rendered mode per proof game
(lantern-keeper, cloudstep, ember-run), agent-session. Fast length: 120 to 1,000 ticks
each, a few seconds in a debug build for all of them. Long length: 1 hour of game time per sim
mode (216,000 ticks; drift 1,000,000), 5 minutes per render mode (18,000 frames), 30 minutes
of agent session.

## Commands

```bash
# Fast suite (what CI runs on every push, release build, budgets checked)
cargo run --release -q -p engine-cli -- stability
# Long soak, 3 seeds from 100
cargo run --release -q -p engine-cli -- stability --long --seed 100 --seeds 3
# One mode, as a failure report's `reproduce` line says
cargo run --release -q -p engine-cli -- stability --mode physics-3d --seed 7 --ticks 600
# The same through the operation table (CLI or MCP)
cargo run -q -p engine-cli -- op stability_run '{"modes":["scripted"],"length":"long"}'
```

The CLI writes `target/stability/report.json` and, per failed run,
`<mode>-seed<N>.crash.json` (the full result: failures with tick, message and backtrace, timing,
memory, the reproduce command) and `<mode>-seed<N>.inputs.json` (the exact input it was fed).
`sproutyard run <scene> --headless --ticks <N> --seed <S> --input <mode>-seed<S>.inputs.json`
then gives the first run's state hash (test
`nondeterminism_is_caught_and_the_crash_report_replays`). Exit code 1 if any run failed.

## Where it runs

| Where | Length | Timing |
| --- | --- | --- |
| `cargo test` (`crates/engine-cli/tests/stability.rs`) | fast, every mode; in CI each of the four test shares runs its quarter of the modes (`SPROUTYARD_STABILITY_SHARD=k/4`, decision 0746) | not checked (debug) |
| CI job `stability` in `.github/workflows/ci.yml`, Linux whole, Windows in two shards | fast | checked, `SPROUTYARD_BUDGET_SCALE=2` |
| `.github/workflows/stability-soak.yml`, nightly and on demand | long, 3 seeds, first seed = run number, 1 seed per mode per night (the seed moves with the run number), 6 cost-balanced shards per system, runs expected to end by minute 55 of the soak itself (the job limit of 85 minutes also holds checkout and build) | checked, scale 2 |

Reports are kept as workflow artifacts (`stability-fast-*`, `stability-long-<system>-<shard>`).

## Shards, time limit and rotation (decision 0630)

The nightly soak is too long for one job, so it is cut up:

```bash
# Shard 2 of 6, no new run after 50 minutes, start the list 17 modes further on
cargo run --release -q -p engine-cli -- stability --long --shard 2/6 --time-limit-min 50 --rotate 17
# Join the shard reports found below a folder: summary table, issue text, exit 1 if red
cargo run --release -q -p engine-cli -- stability-join --in reports --expect 12 --summary s.md --issue i.md
```

- `--shard k/n`: modes dealt out heaviest first, each to the shard with the least estimated cost so
  far (ticks times a weight per kind: sim 1, agent 5, render 30; a first guess). All n shards cover
  each mode once, in suite order within a shard. The nightly summary lists the slowest real runs and
  the job log has one `run <mode> seed .. seconds ..` line per run: correct the weights from those.
- `--time-limit-min`: no run starts that is expected to end after it (estimate: the same mode's
  earlier seed, or the shard's measured seconds per cost unit times the run's cost, plus 25%;
  the first run always starts). The rate is measured per kind of mode on that machine, since a
  software GPU is several times slower for render modes and not for sim modes. A run still going
  5 minutes after the limit is cut (`cut_grace_s`): not judged, listed in `skipped` with a `note`. What did not start is `skipped` (each with its
  reproduce command) and the report says `complete: false`. That is not a failure.
- `--rotate N`: the shard's list starts N modes further on (wrapping). The nightly job passes
  its run number, so with m modes in a shard every mode runs long at least once in m nights.
- `report.json` is rewritten after every run, `finished: false` until the last. A cancelled job's
  upload still holds every finished run; the join job reads `finished: false` as a red night.
- The join job is red for a failed run, a shard that did not finish, an unreadable or missing
  report. It opens or updates one issue labelled `nightly` (a scheduled green night closes it, decision 0651) with the failing modes and their
  reproduce commands. Dispatch the workflow with `plant_fault` to test the alarm: shard 1 gets a
  panic, the run turns red, the issue text is printed and no issue is made.

## Fixing a failure (for an agent)

1. Read the crash report: `failures[0].kind`, `tick`, `message`, `backtrace`.
2. Run its `reproduce` command; it gives the same failure (same seed, same input).
3. For `nondeterminism` and `snapshot`, bisect the tick with shorter `--ticks`; check the
   determinism list in ARCHITECTURE.md.
4. For `memory`, compare `engine_events` and `entities_end` with `entities_start`; anything that
   grows per tick is the suspect.
5. Fix, rerun the mode, then the whole fast suite.

## Testing the harness

`stability_run` takes `inject` (panic at a tick, hang at a tick, a different RNG seed in the
replay, a sleep per tick, memory kept per tick). The tests use it to prove each failure kind is
caught. Never use it in the suite file.

## Not covered yet

- Frame budgets in CI: shared runners only have software GPUs, so CI checks tick budgets and
  records frame times without judging them. Run the suite on a machine with a real GPU (or the
  headset machine) to check frame budgets: `cargo run --release -q -p engine-cli -- stability`.

- A real window and a real audio device (the `render` kind runs the same loop offscreen; opening
  windows on a user's screen needs the owner's approval).
- GPU driver memory: the heap probe sees only the Rust heap (decision 0069); resident growth
  is reported as `resident_growth_mib` but not judged.
- Single slow frames: budgets judge p99, and a fast run has about 100 frames, so one stalled
  frame passes. Read `frame.max_ms` too (the first hardware GPU run found a 42 ms model decode
  this way, fixed by decision 0068).
