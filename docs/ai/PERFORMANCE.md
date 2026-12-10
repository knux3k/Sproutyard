# Performance

Target: a large VR factory game, stereo at 90 Hz (11.1 ms per frame), on a mid-range desktop
GPU. Decisions: 0023 (budgets), 0024 (jobs), 0025 (renderer), 0026 (factory module).

## Budgets

| What | Budget | Checked by |
| --- | --- | --- |
| Whole frame (sim + render CPU + GPU) | 11.1 ms | not in CI yet (needs a real GPU) |
| Factory sim tick, 4x stress (952 machines, 15k slots), p99 | 2 ms | `perf_budgets::sim_tick_budgets` |
| Factory sim tick, 32x (7,616 machines, 122k slots), average | 2 ms | `perf_budgets::sim_tick_budgets` |
| Load the 32x factory scene | 5 s | `perf_budgets::sim_tick_budgets` |
| Main-thread part of a save, 4x factory (`Sim::capture`) | 2 ms | `perf_budgets::save_capture_budget` |
| Render CPU, 32x factory, 2 eyes, p50 | 4 ms | `perf_budgets::render_cpu_budget` |
| Build a 10,000 entity scene in one batch; one edit of it (file, live session) | 2 s; 20 ms, 500 ms | `engine_budgets::scene_edit_budgets` |
| Tick of 1,000 scripts: empty `update`; read, change and write `Transform` | 5 ms; 18 ms | `engine_budgets::script_budgets` |
| Tick of 10,000 children in chains of four under 2,500 moving parents | 3 ms | `engine_budgets::hierarchy_budgets` |
| 1 km terrain at 1 m cells (WLD-3): load; still tick; tick with a 4 m stroke; render CPU, 2 eyes, p50 | 1 s; 0.1 ms; 3 ms; 3 ms | `engine_budgets::terrain_budgets` |
| Smooth motion (decision 0410), 10,000 moving models: record per frame; blended extract over the plain one | 1.5 ms; 1.5 ms | `engine_budgets::frame_interpolation_budgets` |
| Draw calls for a factory frame | fixed per asset and part, independent of scale | `perf_proofs` (every `cargo test`) |
| Sim result independent of job threads | same state hash with 1 and 3 threads | `perf_proofs` (every `cargo test`) |

CI multiplies timing budgets by `SPROUTYARD_BUDGET_SCALE=2` (job `perf` in
`.github/workflows/ci.yml`).

## How to measure

```bash
# Timing budgets (release, one test at a time)
cargo test --release -p engine-cli --test engine_budgets -- --ignored --test-threads=1 --nocapture
cargo test --release -p sproutyard-example-factory --test perf_budgets -- --ignored --test-threads=1 --nocapture

# A factory of a given size, then its tick cost. The factory is an example module, not part
# of the engine (decision 0290): `factory-bench` is the CLI with it added.
cargo run --release -q -p sproutyard-example-factory --bin factory-bench -- op perf_factory_scene '{"out":"target/f4.scene.json","scale":4}'
cargo run --release -q -p sproutyard-example-factory --bin factory-bench -- op perf_sim '{"scene":"target/f4.scene.json","ticks":1200}'

# Rendering with an emulated headset (2 eyes, 2160x2160 each, 64 mm IPD, head yaw)
cargo run --release -q -p sproutyard-example-factory --bin factory-bench -- bench target/f4.scene.json --headset --frames 120
```

`perf_sim` reports average, p50, p99 and max per tick, load time, thread count and the state
hash. `bench` reports phase medians (sim, extract, record, GPU wait) and `RenderStats` (views,
draw calls, instances, triangles, culled, shadow instances). `--no-cull` turns frustum culling
off for a before/after comparison. `--in-flight 2` lets the GPU draw one frame while the next
is recorded (a game loop's frame queue); `--gpu-passes` gives GPU milliseconds per pass
(decision 0103). Set `SPROUTYARD_JOB_THREADS` to compare thread counts.

## Results (Linux container, Mesa lavapipe software GPU, release)

| Measure | Value |
| --- | --- |
| Sim tick 4x, p99 | 0.03 ms |
| Sim tick 32x, average | 0.20 ms |
| Sim tick 128x, average | 0.8 ms |
| Load 32x | 0.53 s |
| Save 4x: `Sim::capture` / whole snapshot as text | 0.75 ms / 72 ms (2.3 MB) |
| Render CPU 32x stereo, p50 | 3.1 ms (extract about 1.2 ms) |
| 10,000 cubes, mono, CPU frame, before / after instancing | 153 ms / 12 ms, 1 draw call |

GPU time on a real desktop GPU and headset is UNVERIFIED (`docs/ai/UNVERIFIED.md`).

## The shared suite (decision 0100)

Every session that changes speed runs the same suite before and after, on the same machine,
and compares the two reports. Outputs are checked before timings.

```bash
cargo build --release -p engine-cli
target/release/sproutyard op perf_suite '{"label":"before"}'     # writes .sproutyard/perf/before.json
# ... change code, rebuild ...
target/release/sproutyard op perf_suite '{"label":"after"}'
target/release/sproutyard op perf_compare '{"base":".sproutyard/perf/before.json","new":".sproutyard/perf/after.json"}'
```

- Cases (suite `core/1`, `crates/engine-agent/src/perf_suite.rs`): `startup/*` (engine
  build, a new process to its first tick), `sim/*` (examples, factory 4x and 32x, the six proof
  games; the factory cases run only in `factory-bench` and are skipped by the plain CLI), `render/*` (1920x1080 mono and 2x2160x2160 headset, MSAA 4). Each case: load time,
  tick or frame percentiles (frame split into sim, extract, record, GPU wait), allocations per
  tick, counted heap, run-to-run noise, state hash, and SHA-256 of a fixed final image.
- `perf_compare` says `outputs_identical: false` when any state hash differs, or any image hash
  differs on the same GPU. A speed change that changes output must be opt-in and labelled.
- Builds for players and numbers quoted against other engines: `cargo build --profile dist`
  (fat LTO, one codegen unit; same outputs, decision 0101).
- `length: "quick"` is a smoke test (a tenth of the ticks, one repeat). `only: ["sim/"]`
  picks cases; `extra_scenes` adds a game's own scenes. `no_gpu` skips render cases.
- Shared PC: build first (never while the bench lock exists), then pass `"lock"` (the PC's
  `pc-bench.lock`), `"lock_owner"`, `"min_idle_s": 300`, `"wait_s": 3600`. The suite takes
  and removes the lock and refuses while the CPU is busy or the desktop is in use.
- Software rasterizers (lavapipe, WARP; `gpu_kind: "Cpu"`) say nothing about GPU time.
- Results and the machine they came from go in [proofs/performance.md](proofs/performance.md), section "Shared performance suite (decision 0100)".

## History (TLS-11, decision 0645)

Every push to main adds the suite's numbers (sim and startup cases, no GPU) to
`history.json` on the branch `perf-history` (`scripts/perf-history.sh`, job `perf` in
`ci.yml`; the job summary says what moved). Newest 200 points per kind of machine.

```bash
git fetch origin perf-history && git show FETCH_HEAD:history.json > .sproutyard/perf/history.json
target/release/sproutyard op perf_history '{"history":".sproutyard/perf/history.json"}'
```

The answer names each case and metric that moved, its size, the noise it had to beat and the
git range `last good..first bad`. Counts (allocations, draw calls, triangles) are exact and
move at 1 %; times need 10 % and 4.5 sigma of their own noise and three points after the step.
Add a report of your own with `"report"`; it writes only the file you name.

Noise floor (ten equal full runs, release, 4-core cloud container, Intel Xeon 2.3 GHz, no
GPU cases; 43 time series, 26 count series): three-sigma noise of a time series has a median
of 18 %, a 90th percentile of 37 % and a maximum of 48 % (`sim/job-swarm` and `load_ms` are
the worst; a first load after a build can be 30 times slower). Counts: identical in all ten
runs except the heap after loading (up to 1.9 %). So a time here is trustworthy only above
about 20 to 50 %, a count above 1 %. GitHub's runners are not measured yet: the first
nights' summaries show the floor in `noise_pct`.

## Realistic scene against Unity (decision 0284)

```bash
target/dist/sproutyard op perf_realistic_scene '{"out":"bench/realistic.scene.json"}'
target/dist/sproutyard bench bench/realistic.scene.json --frames 1000   # second run: textures cached
target/dist/sproutyard bench bench/realistic.scene.json --frames 1000 --in-flight 2   # against Unity
target/dist/sproutyard bench bench/realistic.scene.json --frames 300 --gpu-passes     # where GPU time goes
```

17.9 million triangles, 257 materials, 99 2K textures (BC7), 3,200 moving models, 4 shadow
cascades. `tools/unity-bench/README.md` builds the same scene in Unity and times it.
Results go in [proofs/performance.md](proofs/performance.md).

## Saving

`Sim::snapshot` builds the canonical scene text: tens of milliseconds for a large factory
(decision 0073). In a game loop call `Sim::capture()` on the tick thread (a typed copy) and
`Capture::into_scene(&registry).to_text()` on another thread. `state_hash` also builds the
whole text; do not call it every tick.

## Known next steps

- Frustum culling: done (decision 0080, always on); level of detail opt-in (`LevelOfDetail`).
  Next: GPU or occlusion culling if instance counts grow past a few hundred thousand.
- Persistent instance buffers for objects that do not move.
- Fewer allocations in extract (the largest share of render CPU).
- A simulation rate separate from the frame rate, with interpolation everywhere (factory items
  already interpolate).
- Game-authored job bodies: done as job TypeScript (decision 0030, `docs/ai/JOBS-TS.md`):
  about 50x the script interpreter, about 4x the time of a Rust job body on one thread
  (`cargo run --release -p engine-jobs-ts --example jobs_ts_bench`).
