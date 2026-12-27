# 0904: Warm-up builds its pipelines on several threads

Status: accepted. Builds on 0412 (warm-up and late pipelines) and 0722 (stored game shaders
built when stored).

## Problem

Warm-up made every pipeline a scene can need one after another on the render thread. A big
game wants over a hundred in its first frame; on a software Vulkan driver that frame took
about 20 s, and seconds on a real PC with a cold driver cache. wgpu's `Device` may be used
from several threads, and drivers compile pipelines on the calling thread, so the wait used
one core of many.

## Decision

- `Renderer::warm_pipelines` first lists what it wants, in a fixed order: the stored game
  shaders' stereo and coverage forms by shader name, then per target the lit, skinned and
  particle variants. `warm::build_all` builds the list on up to N scoped threads
  (`sproutyard-warm-<n>`, N = available cores minus one, at least one and at most six, see below); each takes the next
  item not taken. Every item names its slot (a variant's `OnceLock`, a form's `OnceLock`), so
  where a pipeline ends up never depends on timing. Threads are scoped: all have ended when
  the call returns, and a panic in one goes on in the caller.
- Stored game shaders compile the same way, before the frame's drawn shaders are looked up
  (`Renderer::warm_game_sources`, once per store change): on the render thread each gets a
  plan (options, composed source, layouts, made there as the shading keeps them); the
  workers compile modules and pipelines from the plans (`GameCompiler`, which needs only the
  device and the pipeline maker; error scopes are per thread in wgpu); the results are kept
  in name order. `build_game_shader` is plan plus compile, so reloads and drawn file shaders
  build as before.
- Pipelines made while late (after the first frame, outside `warm_up`) are built on one
  thread, so `late_pipeline_names` keeps the order they were asked in. The late count and
  `warm_up` are unchanged.
- `Renderer::warming() -> Option<WarmProgress { done, total }>` is `Some` while a batch is
  still being built. A frame still waits for its batch, so outside `prepare` it is `None`
  today; it is the seam for a host that draws a loading view instead. That host change is
  not made here: a first frame that does not wait would return from `prepare` with the
  batch on long-lived workers (the items hold borrows today, so they would need owned
  handles: the caches behind `Arc`) and draw nothing until `warming()` is `None`.
- `Renderer::set_warm_workers(n)` sets the thread count (0 is the default), for tests and
  comparisons. No pipeline cache (wgpu's needs `unsafe`).

## Measured

`crates/engine-render/tests/warm_parallel.rs`, `first_frame_of_a_big_scene_timed` (ignored;
release, lavapipe, `MESA_SHADER_CACHE_DISABLE=true`, 4 cores): the showcase scene with a
tone curve, cut-outs under 4x multisampling and 24 stored game shaders makes 137 pipelines
in its first frame (25 more at set-up). Before: 21.3, 20.3, 21.6 s. After, 3 workers:
8.3, 9.1, 8.5 s, the same 137 pipelines; one worker on the new code 22.6, 20.8, 20.9 s.
lavapipe compiles on the calling thread, so it does run compiles in parallel (about 2.5
times faster on 3 threads; user time above wall time).

## Checks

`warm_up_on_one_thread_or_several_makes_the_same_pipelines_and_picture` (same pipeline
count, same pixels, no late pipeline); the engine-render suite with a GPU; drift hash.

## Cap on the default thread count (same day)

A review asked for an upper bound: on a 16-core PC the default made 15 threads. The default
is now every core but one, at least one and at most six (`MAX_WORKERS`);
`set_warm_workers(n)` still takes any count, for tests and comparisons.

Measured (release, lavapipe, `MESA_SHADER_CACHE_DISABLE=true`, 4 cores, the timed test's
scene with 24 stored shaders, 162 pipelines, one process per count; peak resident memory
from `VmHWM`): 1 worker 25.4 s, 2063 MB; 2: 14.9 s, 2072 MB; 3: 9.3 s, 2082 MB; 4: 7.6 s,
2093 MB; 6: 9.5 s, 2109 MB; 8: 8.3 s, 2123 MB; 12: 8.7 s, 2165 MB. Each worker costs about
10 MB of peak memory (the compiler's own state and a stack), against about 1.9 GB the frame
needs anyway, so memory does not set the cap. Time does: past the cores there is no gain,
and with 162 items of uneven cost the slowest compiles hold up the frame long before six
threads run out of work. Six keeps a handheld or headset with 8 threads at six (the rest for
loading and the system) and costs a 16-core PC little: about 60 MB at most over one thread.
A real driver's compiler may hold more per thread; that is not measured here.
