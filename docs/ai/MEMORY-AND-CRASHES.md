# Memory and crashes

Normative rules (decision 0032). Two promises to the project owner:

1. **No leaks.** Repeated work (loading and unloading scenes, hot-reloading scripts, spawning
   and destroying entities, loading assets, rendering, long runs) gives its memory back. Memory
   in use levels off; it never grows with time or with the number of times something was done.
2. **Nothing outlives a crash.** If an engine process or a game on it crashes or is killed,
   the engine leaves nothing that stays in use until reboot. Everything it held is either
   reclaimed by the OS when the process dies or removed by the next engine start.

## What the OS reclaims by itself, and what it does not

Reclaimed when a process dies, whatever the cause: its heap, threads, open files and file
locks, sockets and listening ports, GPU objects and the driver's per-process memory, audio
devices, VR runtime sessions held through the OS (the runtime sees the client disconnect).

Not reclaimed, so the engine must manage them:

| Thing | Rule | Mechanism |
| --- | --- | --- |
| Child processes | Start every one with `engine_host::spawn` (or `engine_host::output` to run to completion), never `Command::spawn`, `output` or `status`. | Windows: the engine process is in a kill-on-close job object (`engine_host::init`), inherited by all descendants. Linux: `PR_SET_PDEATHSIG = SIGKILL`, set on a spawner thread that lives as long as the process. |
| Files outside the project | Write them under `engine_host::temp_dir(tag)` (or `run_dir()`), never straight into the system temp folder. | Per-process run folder `<temp>/sproutyard/runs/<pid>-<n>/` held by an OS file lock; `init` sweeps folders whose lock is free; `shutdown` removes this process's folder on a clean exit. `SPROUTYARD_RUN_ROOT` moves the root (tests). |
| Files a crash must not leave half-written (saves, settings) | Replace them with `engine_host::write_replacing(target, bytes, backup)`, never `fs::write` over the old file. | Temp file beside the target, flushed, old file renamed to the backup, temp renamed onto the target, folder flushed (decision 0077). |
| Named OS objects (named shared memory, named pipes, semaphores, lock files outside the run folder, fixed TCP ports) | Do not create them. If one is ever needed, write a decision record first and make the next start clean it up. | None exist today. |
| Detached processes (meant to outlive the engine, e.g. opening a browser) | Not allowed without a decision record. | - |

Every engine binary calls `engine_host::init()` first (the CLI does in `main`) and
`engine_host::shutdown()` on the way out. A panic or kill skips `shutdown`; the next start
sweeps.

## Bounded growth inside a process

Anything that records history must have a bound:

- `EventLog` (`crates/engine-core/src/module.rs`) keeps the last `EventLog::KEEP` (16,384)
  events as a ring; `dropped` counts the rest. Readers keep absolute positions (`end()`,
  `since(pos)`) or read one tick (`of_tick`). `observe_events` reports `dropped`.
- Session logs keep the last `session::LOG_KEEP` (1,000) entries; `seq` stays absolute.
- `Sim::step` calls `World::clear_trackers()` after every tick. Without it bevy_ecs keeps a
  record of every removed component forever (resources are entities, so taking a resource
  out counts). Systems must not rely on `RemovedComponents` across ticks.
- The renderer's GPU asset cache grows with the assets drawn; call `Renderer::trim(frame)` (or
  `Offscreen::trim`) after switching scenes.
- The BC7 texture cache (decision 0283, `engine_assets::compress`) is on disk, bounded at
  `CACHE_LIMIT` (2 GB) by least-recently-used eviction; files are written then renamed.
- Materials of game shaders and textures of entity surfaces are kept while recent frames draw
  them; past a limit the rest go (decision 0774). A cache a single frame can overfill must
  evict by last use, never empty itself: it would load everything again every frame.
- Kept on purpose, freed with their session: input recordings (one entry per action change),
  named snapshots (`session_snapshot`). Stopping the session frees them. A player's game keeps
  no recording: a host calls `engine_input::keep_recording(world, false)` every frame.

New caches and logs: give them a bound or a documented owner that frees them, and add them to
the leak test.

## Scripts and game errors fail as data

- Script heap: `engine_script::MEMORY_LIMIT` (64 MB) per world. Past it, allocation throws
  inside the script; the error becomes a `script_error` event and the tick goes on.
- Work per call: `STEP_BUDGET` interrupt checks (about a second of looping). Engine calls,
  entities made, text, scans, queries and promise jobs are charged to it too (0773): at most
  200,000 spawns or 3.2 million engine calls. Past it the call is stopped with
  `script.budget`; at load time it is a load error. Runaway `await`s restart the script engine.
- Entities: `engine_script::MAX_ENTITIES` (500,000) in a world scripts add to.
- Stack: `STACK_LIMIT` (512 KB); deep recursion throws `RangeError`.
- A Rust panic under a script call (engine bug, or an engine function used at module top
  level) is caught at the call and reported as `script.engine_panic`.
- `Agent::call` catches panics in operations: the result is an `agent.panic` diagnostic, the
  operation table stays intact, and a live session named in the input is closed because its
  state may be half-updated. The MCP server keeps serving.

## A frame that cannot be drawn whole

`Renderer::prepare` returns diagnostics. A running game (window, headset, web page) passes them
to `engine_render::Problems` (0773): an error before the first drawn frame ends the run, later
ones and warnings are logged once and the frame is drawn without the broken part. A picture
made on request (`Offscreen`) still fails on any error. A new host loop does the same; never
end a loop because `prepare` returned something.

## A shipped game's crash (decision 0612)

A packaged game keeps, under its data folder (`%APPDATA%\<game>` or `~/.local/share/<game>`):

- `logs/sproutyard.log`: start, problems, error events, end or crash; renamed to
  `sproutyard.1.log` at 1 MiB, so 2 MiB at most.
- `crashes/rolling/snapshot.msave`: the state every 600 ticks, written off the tick by the
  save writer. In memory: every input the window queued since it (at most 50,000) and the
  last 200 log lines.
- On a panic (caught after it unwinds out of the window run) or a fatal error:
  `crashes/crash-<time>-<n>/` with `crash.json` (kind, error, place, last tick, engine and
  game versions, content hash, platform, GPU, scene), `snapshot.msave`, `inputs.json` and
  `log.txt`. The newest five folders stay. The error box names the folder.
- Every line and field passes `engine_host::scrub`: no user or machine name, no absolute
  path. `sproutyard replay <folder>` (operation `crash_replay`) finds the tick and the error
  again headless.
- A lost GPU device is not a crash: the window opens a new device (three times at most per
  run), then stops with `render.device_lost` (decision 0613).

## Proofs (rerun these)

| What | Test |
| --- | --- |
| Heap flat over session load/unload, long runs, hot reload, entity churn, screenshots | `crates/engine-agent/tests/leaks.rs` (counting allocator; one test per binary) |
| GPU objects come back after repeated setups and scene switches | `gpu_objects_come_back_after_repeated_setups_and_trims` in `crates/engine-render/tests/render.rs` |
| Children die when the engine is killed; killed run folders are swept | `crates/engine-host/tests/crash.rs` |
| A CLI run killed mid-simulation is cleaned up by the next start | `crates/engine-cli/tests/crash.rs` |
| Misbehaving scripts (endless loop, out of memory, deep recursion, engine call at load) | `crates/engine-script/tests/misbehaving.rs` |
| Panicking operation | `a_panicking_operation_is_an_error_and_the_agent_keeps_serving` in `crates/engine-agent/src/lib.rs` |
| No leaks in the C script runtime (QuickJS) | CI job `leaks (valgrind)` in `.github/workflows/ci.yml` |

Run the valgrind job locally on Linux:

```bash
UNDER_VALGRIND=1 CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_RUNNER="valgrind --leak-check=full --errors-for-leak-kinds=definite --show-leak-kinds=definite --error-exitcode=9 -q" \
  cargo test -p engine-core -p engine-host -p engine-script -- --test-threads=1
```

## Measuring memory

- Rust heap: `engine_host::alloc::stats()` (`live_bytes`, `peak_bytes`, ...) in binaries
  that install `engine_host::alloc::Counting` as `#[global_allocator]` (the `sproutyard`
  binary does). `observe_stats` reports it as `process_heap_bytes`.
- Script heap: `engine_script::heap_bytes(world)`, `observe_stats.script_heap_bytes`.
- GPU: `Gpu::live_objects()` (buffers, textures, views, bind groups, samplers, pipelines).
- Event log size: `observe_stats.events_held`.
