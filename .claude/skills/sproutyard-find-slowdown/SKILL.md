---
name: sproutyard-find-slowdown
description: Measure and fix slow ticks, slow frames, hitches and memory growth in a game. Use when a game misses its frame budget, stutters, grows in memory, or before claiming any performance number.
---

# Find a slowdown

Measure first, with a release build, and say which machine and GPU the number came from. A
debug build or a software GPU gives timings that mean nothing for a budget.

Budget to hold in VR: 11.1 ms per frame at 90 Hz for simulation, render CPU and GPU together,
both eyes.

## Split the frame

1. Simulation only:
   `sproutyard op perf_sim '{"scene": "scenes/main.scene.json", "ticks": 1200}' --json`
   gives `avg_ms`, `p50_ms`, `p99_ms`, `max_ms` per tick, `load_ms` and `allocs_per_tick`.
2. Whole frame, no window: `sproutyard bench <scene> --frames 300` reports phase medians
   (simulation, extract, record, GPU wait) and draw calls, instances and triangles. Add
   `--headset` for two eyes at headset resolution.
3. Which system: `observe_profile` with `scene` and `ticks` (or on a session after
   `"start": true`) names the costliest systems, the slowest ticks and what was slow in each,
   stage shares, allocations per tick and hitches; `trace` writes a file for Perfetto. Fields,
   names like `physics:physics#2`, `--trace` and the F3 overlay: page `profiles.md`.
   `observe_stats` with `"scripts": true` gives time per script file.
   Physics is the cost: `observe_physics` (bodies awake, islands, contacts, the ten costliest
   bodies, physics ms) and the tuning knobs `PhysicsTuning`: page `physics.md`.
4. One frame's GPU work: `observe_frame` (draw calls, triangles, instances drawn and culled,
   texture bytes, GPU ms per pass); `observe_screenshot` with `view` `overdraw`,
   `light_count` or `lod` shows where.

Read p99 and max, not only the average: one stalled frame is a hitch.

## Then fix the largest part

| Symptom | Likely cause | Do |
| --- | --- | --- |
| High tick time, grows with entity count | a script looping over many items | move the loop to a job (skill `sproutyard-write-job`) |
| High tick time in one script (`scripts: true` names it) | repeated `engine.query` or `engine.find` every tick | keep ids in `self.state` |
| Many entities, one script acting every few ticks | `self.state` parsed each turn | return before touching it (0733) |
| Tick time rises over a run | entities or events never removed | compare entity counts at start and end |
| Draw calls grow with object count | many different models or materials | reuse one model and material so copies batch into one instanced draw; many copies of one thing: `JobDraw` |
| GPU wait dominates | resolution, shadows, bloom, shadow-casting local lights, far detail | skill `sproutyard-light-scene`, section Cost; skill `sproutyard-tune-render-cost` |
| One long frame when something first appears | a pipeline compile (`late_pipelines` above 0 in `observe_stats`, stability or `--frame-stats`), or a large model upload | at a loading pause call `Renderer::warm_up` (0412); slim the model |
| One long tick when a new thing shows | one-off work in the tick | `Jobs::later` |
| Slow save | the whole scene text built on the tick | save from a copy off the tick (skill `sproutyard-add-rust-code`) |
| Result changes with thread count | a job writing outside its chunk | fix the job; run `perf_sim` with `threads` 1 and 4 and compare hashes |

Change one thing, measure again with the same seed and ticks.

## Before and after over many scenes

`perf_suite` with `label` (and `extra_scenes` for a game's scenes) writes a report;
`perf_compare` with `base` and `new` checks state and image hashes first, then timings.
`outputs_identical` false means the change altered results. For small gains run each
build three times, alternating. On a shared machine pass `lock`, `min_idle_s` and
`wait_s`; read `warnings` first.

## Memory and long runs

`sproutyard stability --mode <name> --long` checks memory growth after warm-up, hangs and
time budgets over a long seeded run (skill `sproutyard-test-game`).

## Checks

Report before and after with: build type, machine class, GPU, scene, ticks, p99 and max.
Compare with another engine only on the same content and machine.

## Windowed play feel

Opening a window on a person's machine needs their OK. Frame pacing flags and numbers
(`--frame-stats`, latency, judder): page `profiles.md`.
