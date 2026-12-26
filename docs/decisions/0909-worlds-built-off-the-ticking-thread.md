# 0909: A scene change's or a restore's world can be built off the ticking thread

Status: accepted. Supersedes the "built on the main thread in one frame" line of 0552. Builds
on 0176 (scene changes), 0348 (carry-over), 0367 (restores) and 0888 (the scene folder).

## Problem

A scene change held by a window (0552) reads its file off the frame, but the new world (the
scene parsed, every module's `init`, prefabs, scripts compiled, terrain baked) was still built
inside one frame on the thread that ticks and draws. A heavy scene froze the picture for that
long; in a headset the whole view froze. A save load did the same.

## Decision

- `Sim` splits a world change in two, as in C a worker that fills a struct and a main loop that
  swaps a pointer:
  - **The build** (`engine_core::build::SceneBuild`, `Send`): a shared registry
    (`Sim.registry` is now an `Arc<Registry>`), the shared module list, the new scene folder,
    the tick and random state, and the scene text or the snapshot. It makes the world and runs
    every init (and, for a snapshot, each module's `load`). It reads nothing of the running
    world.
  - **The commit**, on the thread that ticks: the game state and adds of the tick that asked,
    each module's `carry_over`, the event log, the folder, a new schedule, then the rest of the
    tick (adds, cells, trackers); for a restore, the rewound event log. Unchanged from before.
- API: `Sim::begin_scene_change(text)` (the held change) and `Sim::begin_restore(snapshot)`
  start a build on a thread named `sproutyard-world-build` with a 64 MiB stack (the stability
  soak's size; inits may run scripts and deep loads). `Sim::poll_build()` commits it once it has
  ended and never waits; `Sim::finish_build()` waits; `Sim::building()` says one is under way;
  `Sim::drop_build()` stops it. `finish_scene_change` and `restore` stay and build on the
  calling thread through the same code, so headless runs, tests and agent sessions do not
  change.
- A dedicated thread, not `Jobs::later`: later work must use an inline pool (0716), which would
  serialise the jobs an init runs. No tick runs during a build, so the build may use the pool.
- Nothing may tick while a build runs. `Sim::step` over one waits for it and commits it first,
  so a caller that forgets still gets every tick in order.
- Stopping: `drop_build` (and dropping the `Sim`) sets a flag the build reads between inits,
  waits for the init under way and drops the half-built world, so no thread outlives its `Sim`.
  A stopped scene change is held again, so a later step still makes it.
- A panic in an init is caught on the build thread and raised again where the result is taken
  (`poll_build`, `finish_build`), so it ends the run as before and nothing waits forever.
- Thread-locals cross with `engine_core::build::ThreadCarrier`: what the asking thread runs
  before (into the build thread) and what comes back (from it). `engine-agent` registers two:
  crash notes (the panic hook's note, so a crash keeper reads it on the loop thread) and the
  read-only project root of an operation.
- The promise to games, in `Module::init`'s docs: one world's inits run one at a time, in
  registration order, on one thread, with that world to themselves; that thread may be neither
  the one that ticks nor the one that draws, so leave nothing bound to a thread. On the web
  (`wasm32`) the build runs on the page's thread, inside the call.
- `Sim` is checked to be `Send` at compile time.

## Alternatives

- Move the whole `Sim` to a thread and back: every host hook would have to skip while it is
  gone, and input read meanwhile would need a buffer of its own. Rejected.
- Slice `init` across frames: a resumable init in every crate and game, and one long init still
  freezes its frame. Rejected.
- A thread that submits frames while the frame thread builds: winit keeps the window on its
  thread, and the headset would have to hand its renderer and controls back and forth.
  Rejected.

## Consequences

- Ticks, random state, the event log, state hashes and input recordings are the same however
  long a build takes; only when the frames go on differs.
- An init that keeps a `thread_local!` for its systems breaks. None in the engine does (the
  thread-locals are scratch, crash notes or web only).
- No `unsafe`.

## Tests

- `engine-core` `tests/scene_build.rs`: inits in registration order on one thread that is not
  the ticking one and is named `sproutyard-world-build`, never two at once; the same hashes and
  events with a change built off the thread, also for a missing and a broken file; a panic in an
  init comes back with its carried notes and does not hang; a step waits for a build, a dropped
  build is held again; a `Sim` dropped mid-build leaves no thread holding its modules; a restore
  built off the thread is the same restore, and a bad one fails as data.
- `engine-agent` `a_world_built_on_its_thread_keeps_the_read_only_root_and_hands_back_crash_notes`.
- `engine-cli` `tests/scene_build.rs`: the levels example (scripts, physics, one change) gives
  the same state hash at each of 180 ticks and the same input recording.
