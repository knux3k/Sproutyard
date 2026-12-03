---
name: marionette-find-slowdown
description: Measure and fix slow ticks, slow frames, hitches and memory growth in a Marionette game with the engine's tools. Use when a game misses its frame budget, stutters, grows in memory, or before claiming any performance number.
---

# Find a slowdown

Measure first, with a release build, and say which machine and GPU the number came from. A
debug build or a software GPU gives timings that mean nothing for a budget.

Budget to hold in VR: 11.1 ms per frame at 90 Hz for simulation, render CPU and GPU together,
both eyes.

## Split the frame

1. Simulation only:
   `marionette op perf_sim '{"scene": "scenes/main.scene.json", "ticks": 1200}' --json`
   gives `avg_ms`, `p50_ms`, `p99_ms`, `max_ms` per tick, `load_ms` and `allocs_per_tick`.
2. Whole frame, no window: `marionette bench <scene> --frames 300` reports phase medians
   (simulation, extract, record, GPU wait) and draw calls, instances and triangles. Add
   `--headset` for two eyes at headset resolution.
3. A live session: `observe_stats` after `session_step` (step time, heap bytes); with
   `"scripts": true` also time and turns per script file, slowest first.

Read p99 and max, not only the average: one stalled frame is a visible hitch.

## Then fix the largest part

| Symptom | Likely cause | Do |
| --- | --- | --- |
| High tick time, grows with entity count | a script looping over many items | move the loop to a job (skill `marionette-write-job`) |
| High tick time in one script (`scripts: true` names it) | repeated `engine.query` or `engine.find` every tick | keep ids in `self.state` |
| Tick time rises over a run | entities or events never removed | compare entity counts at start and end; destroy what is done |
| Draw calls grow with object count | many different models or materials | reuse one model and material so copies batch into one instanced draw; many copies of one thing: `JobDraw` |
| GPU wait dominates | resolution, shadows, bloom, shadow-casting local lights, far detail | skill `marionette-light-scene`, section Cost; skill `marionette-tune-render-cost` |
| One long frame when something first appears | a pipeline compile (`late_pipelines` above 0 in `observe_stats`, stability or `--frame-stats`), or a large model upload | at a loading pause call `Renderer::warm_up` (0412); slim the model |
| One long tick when a new thing is first met (a mesh grown, a texture baked) | one-off work the drawing needs, done inside the tick | `jobs.later(work)` returns a `Later`; `take()` it on a later tick and draw the thing once it is there (decision 0716; inline in headless runs, so tests and pictures do not change) |
| Slow save | building the whole scene text on the tick | save from a copy off the tick (a Rust module can; skill `marionette-add-rust-code`) |
| Result changes with thread count | a job writing outside its chunk | fix the job; run `perf_sim` with `threads` 1 and 4 and compare hashes |

Change one thing, measure again with the same seed and ticks; keep the number.

## Before and after over many scenes

`perf_suite` with `label` (and `extra_scenes` for a game's scenes) writes a report;
`perf_compare` with `base` and `new` checks state and image hashes first, then timings.
`outputs_identical` false means the change altered results. For small gains run each
build three times, alternating, and pass lists. On a shared machine pass `lock`,
`min_idle_s` and `wait_s`; read `warnings` before trusting a number.

## Memory and long runs

`marionette stability --mode <name> --long` checks memory growth after warm-up, hangs and
time budgets over a long seeded run (skill `marionette-test-game`).

## Checks

Report before and after with: build type, machine class, GPU, scene, ticks, p99 and max.
Never compare against another engine unless both ran the same content on the same machine.

## Windowed play feel

Opening a window on a person's machine needs their OK. `marionette run <scene> --seconds 10
--mute --frame-stats frames.json` prints pacing under `frames`: `interval` (16.7 ms at 60 Hz
vsync), `missed_refreshes`, `input_latency` (event to present; the display adds about
`frame_latency` refreshes), `ticks_per_frame` (outside `1` at refresh = tick rate is judder).
Lower latency: `--frame-latency 1`; no vsync: `--present mailbox` or `--present immediate
--fps-cap 240`; `--fullscreen` (F11 or Alt+Enter toggles), `--grab-cursor` for mouse look,
`--keep-escape` to give Escape to the game. Compare runs on the same display only.
