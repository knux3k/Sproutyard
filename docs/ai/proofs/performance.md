# Proofs: Performance, porting and saving

## Performance (workstream WP)

Proofs: `cargo test -p sproutyard-example-factory --test perf_proofs` (thread-independent factory hash,
draw calls and instances with 2 eyes); `cargo test -p engine-jobs`;
`cargo test -p sproutyard-example-factory` (also its stability modes and the `perf_suite`
factory cases, decision 0290); timing budgets in release:
`cargo test --release -p sproutyard-example-factory --test perf_budgets -- --ignored --test-threads=1`.
Numbers and budgets: `docs/ai/PERFORMANCE.md`.

## Porting Burst jobs (decision 0072)

- `cargo test -p engine-port --test port unity_jobs_partials_and_tuples`: fixture
  `tests/fixtures/unity-jobs` (job struct, data struct, partial class over two files, tuple
  types): role `job`, summary `jobs`, one merged partial class, native-container and `math.*`
  statuses, and the `jobs.rs` skeleton compiles with `rustc` when it is on the path.
- Private slice of a real game (not in the repository): scan without a panic, 3 jobs found,
  `jobs.rs` compiled unchanged; the hand port ran 0.12 ms per tick at 4x and 0.2 ms at 8x
  (release, one thread, container), same state hash with 1 and 4 threads.

## Saving off the tick (decision 0073)

- `cargo test -p engine-cli --test perf_proofs capture_saved_on_another_thread_equals_snapshot`:
  factory and swarm scenes; the scene built from `Sim::capture` on another thread equals the
  snapshot byte for byte.
- `cargo test --release -p engine-cli --test perf_budgets -- --ignored save_capture_budget`:
  4x factory capture 0.75 ms (budget 2 ms); the whole snapshot as text 72 ms, 2.3 MB (container).

## Serializable to serde (decision 0240)

- `cargo test -p engine-port --test port serde`: a synthetic C# fixture
  (`tests/fixtures/serial`) generates `tests/generated/serial_fixture.rs`, which is committed,
  compiled and checked equal to the generator's output (`SPROUTYARD_BLESS=1` rewrites it).
  Checks: missing keys keep initializers, byte order mark ignored, unknown keys ignored,
  unknown enum integers and raw JSON survive a round trip, field order base class first.
- `serde_generation_writes_once_and_reports` (engine-cli `port_e2e`): the operation returns
  code on a dry run, writes once, refuses to overwrite, and reports skipped fields.
- Not checked against files written by a real Unity build.
- Decision 0241 (`serde_generator_handles_consts_properties_and_external_types`): const and
  static initializers, `float.MinValue`, qualified `new`, expression-bodied properties,
  external types (including a replaced vector type) and unknown element types. On a real
  project's save classes (private) the generator now leaves no unresolved or untranslated
  entries.

## Shared performance suite (decision 0100) and the `dist` profile (decision 0101)

- `cargo test -p engine-cli --test perf_suite`: a quick run repeats state hashes, two runs
  compare as identical, a changed hash is reported, several runs per side compare without
  changes, a held bench lock refuses the run and the run removes its own lock.
- Build settings, same source, suite `core/1`: `release`, thin LTO, fat LTO + 1 codegen unit,
  1 codegen unit, fat LTO + `x86-64-v3`. Every state hash and every image hash (same GPU)
  equal to `release`, in the cloud (lavapipe) and on an 8-core desktop CPU with an RTX 2080.
  Timing results: decision 0101.

Baseline, `release`, one run (p50 / p99 ms per tick; allocations per tick):

| Case | Cloud 4-core VM | 8-core desktop CPU | Allocs/tick |
| --- | --- | --- | --- |
| startup/engine (build engine) | 2.97 / 5.35 | 2.78 / 3.29 | |
| startup/process (new process to first tick) | 13.7 | 79.6 (Windows) | |
| sim/factory-32x (load 0.8 s cloud, 1.2 s PC) | 0.157 / 0.340 | 0.131 / 0.287 | 81 |
| sim/game-ember-run | 0.61 / 1.20 | 0.78 | 2,168 |
| sim/game-signal-yard | 0.58 / 1.28 | 0.86 | 1,750 |
| sim/game-cloudstep | 0.45 / 0.80 | 0.68 | 1,803 |
| sim/scripts | 0.092 / 0.199 | | 359 |
| render/looks-1080p frame | software GPU | 1.00 / 1.45 | |
| render/game-crystal-ward-1080p frame | software GPU | 0.96 / 1.48 | |
| render/factory-4x-headset frame | software GPU | 0.89 / 1.36 | |
| render/factory-32x-headset frame | software GPU | 4.03 / 7.99 | |

UNVERIFIED: GPU time by timestamp queries (only submit-to-idle), PGO, ARM CPUs, AMD or
Intel GPUs. The alternated desktop run of `release` against `dist` is pending (single runs
agree with the cloud). Large allocation counts per tick in script-driven games are the first
target of the optimization pass.

## Script allocations (decisions 0363, 0364)

`perf_suite` `{"only": ["sim/game-"], "no_gpu": true, "repeats": 5}`, release, 4-core cloud
VM, counted Rust heap (the script engine's own `malloc` is not counted), idle games. State
hashes identical before and after (`perf_compare`: `outputs_identical`). Tick times moved
within this machine's noise, so only the counts are recorded.

| Case | Allocs/tick before | After |
| --- | --- | --- |
| sim/game-lantern-keeper | 383 | 101 |
| sim/game-ember-run | 601 | 238 |
| sim/game-cloudstep | 567 | 270 |
| sim/game-crystal-ward | 513 | 278 |
| sim/game-dust-circuit | 646 | 285 |
| sim/game-signal-yard | 635 | 281 |
| 1,000 scripts moving their `Transform` (`script_budgets`) | 19,526 | 2,091 |

Budgets in `script_budgets` (`engine_budgets.rs`): each proof game at most 350, the 1,000
moving scripts at most 2,500. The script stage is about 30 of a proof game's allocations per
tick; the rest is physics and other stages (decision 0363). Error positions and repeats:
`script_errors_name_the_typescript_position_and_the_entity_once_with_a_count`; cost per file:
`observe_stats_lists_script_files_by_time_with_turns_and_pages` (both in `script_e2e.rs`).

## Realistic scene against Unity (decision 0284)

First run, 2026-11-14, main at `afb832a`, 8-core desktop CPU, RTX 2080, `--profile dist`; Unity
6000.3.4f1, URP 17.3.0, an empty project built by `tools/unity-bench` (no script changes
needed). 1920x1080, 4x MSAA, 1,000 timed frames after warm-up. Sproutyard on Vulkan, offscreen;
Unity on Direct3D 12, a window, vertical sync off.

| | Frame p50 / p99 ms | Where the time goes (p50 ms) |
| --- | --- | --- |
| Sproutyard | 19.31 / 24.73 | GPU wait 10.52, recording 7.95, extract 0.62, sim 0.20 (one after another) |
| Unity | 11.13 / 15.95 | main thread 11.13, render thread 1.40, GPU about 4.3 (overlapped) |
| Unity, static batching | 11.21 / 16.05 | the same |

- Unity is 1.7x faster on this scene. Sproutyard's bench waits for the GPU every frame, so
  its CPU and GPU time add up; overlapped, it would be bound by its GPU at about 10.5 ms,
  still about 2.4x Unity's GPU time. Recording 1,285 draws (24,897 instances) takes 8 ms.
- Sproutyard draws 14.9 million triangles after culling (3,776 parts culled).
- Unity's GPU numbers are rough: some frames report 0 ms (average 3.26 below median 4.29).
- Nobody looked at the Unity player's picture; its log shows no errors.
- Headset, 2 eyes at 2160x2160: 21.05 ms p50 (GPU wait 12.49, recording 7.69), 1,542 draws.
  This run drew a pass per eye: `sproutyard bench --headset` did not turn on single-pass stereo
  (decision 0285) until the fix that followed it.
- Next: the deferred optimization pass (decision 0100) starts from these two gaps, GPU time
  per frame and CPU time per draw.

### After the optimization pass (decisions 0102-0109, 0300)

2026-11-15, main at `81e9ba2`, same PC, scene and settings (driver 595.97). Sproutyard 1,000
frames after 30 warm-up; Unity players unchanged, rerun the same way.

| | Frame p50 / p99 ms | Where the time goes (p50 ms) |
| --- | --- | --- |
| Sproutyard, 2 frames in flight | 6.56 / 6.96 | recording 4.75, GPU wait 0.89, extract 0.69, sim 0.23 |
| Sproutyard, 1 frame in flight | 12.32 / 13.14 | GPU wait 6.68, recording 4.73, extract 0.68, sim 0.22 |
| Unity | 11.23 / 16.04 | main thread 11.22, render thread 1.40, GPU 4.33 |
| Unity, static batching | 11.27 / 16.76 | the same |

- Sproutyard is 1.7x faster than Unity at the median and 2.3x at p99 (2 frames in flight,
  `--in-flight 2`, decision 0103). Recording fell from 9.5 to 4.7 ms; 742 draws (was 786),
  26,745 sun shadow instances (was 30,496).
- GPU time per pass (`--gpu-passes`, p50 ms): main 3.71, sun maps 2.53 / 0.25 / 0.04 / 0.00
  (far to near), about 6.5 in all (was 7.0). Unity's GPU needs about 4.3: GPU time is the
  next gap, the far sun map first.
- Still not like for like: Sproutyard renders offscreen, Unity presents to a window.

### Windowed, after 0301-0303

2026-11-15, main at `ed594cd`, same PC; both present to a 1920x1080 window, vsync off
(`run --present immediate --frame-latency 2 --frame-stats`), MSAA 4, three runs each.

| | Frame p50 / p99 ms |
| --- | --- |
| Sproutyard, windowed | 6.45 / 8.40, 6.45 / 8.45, 6.95 / 11.10 |
| Sproutyard, offscreen, 2 in flight | 6.30 / 8.53 (recording 4.60, GPU wait 0.38) |
| Unity, windowed | 13.43 / 19.92, 14.02 / 21.68, 11.90 / 17.31 |
| Unity, static batching | 13.35 / 19.31, 12.12 / 17.57, 13.31 / 19.04 |

- Like for like now: Sproutyard about 2x faster at the median (about 155 against 75 frames
  per second). Unity's GPU needs about 4.4 ms; its main thread bounds it.
- Sun maps 2.83 to 1.91 ms on the GPU (0302) and vertex reuse 3.69 to 3.25 ms in the main pass
  (0301) leave recording (about 4.6 ms) as Sproutyard's limit.

### Recording copies cut (0304)

Cloud container, lavapipe, realistic scene, 20 frames per run, runs alternated, median
recording ms:

| | Runs | Median |
| --- | --- | --- |
| main (after 0303) | 4.69, 4.60, 4.77, 4.55, 4.59, 4.61 | 4.60 |
| no merge copy | 4.40, 4.22, 4.25, 4.45, 4.05, 4.16 | 4.23 |
| no merge copy, then compact shadow copies | 4.01, 4.08, 4.19, 4.17, 4.10, 4.39 | 4.14 |

- No merge copy: 8 percent less recording, faster in all 6 pairs.
- Compact copies against no merge copy alone (4.24, 4.17, 4.17, 4.13, 4.34, 4.38; median 4.21):
  about 0.07 ms, inside the cloud's noise; nothing on the PC either (below), so removed.
- 1280x720 screenshot byte-identical to main; draws and shadow instances unchanged.

RTX 2080, 1920x1080, MSAA 4, `bench --frames 1000 --warmup 30 --in-flight 2`, runs alternated
(A main before 0304, B both cuts, C no merge copy only):

| | Frame p50 / p99 ms | Record / GPU wait ms |
| --- | --- | --- |
| A | 5.73 / 8.25, 5.74 / 7.97, 5.69 / 6.79 | 4.23 / 0.36, 4.13 / 0.49, 4.08 / 0.52 |
| B | 5.60 / 6.67, 5.62 / 6.68, 5.61 / 6.68 | 3.63 / 1.02, 3.59 / 1.03, 3.61 / 1.06 |
| C | 5.53 / 6.69, 5.65 / 6.67, 5.65 / 6.71 | 3.62 / 0.99, 3.63 / 1.02, 3.65 / 1.01 |

- No merge copy: recording 0.5 ms less, p99 steadier. The frame is now bound by the GPU (main
  pass about 3.3-3.5 ms, sun maps 1.9 ms), so the saving shows up as GPU wait.
- B and C match: compact copies removed.

## Less CPU per frame (FRM-5, decisions 0416, 0417)

2026-12-11, 4-core cloud VM, software Vulkan (lavapipe), release builds of `main` and the
branch, `sproutyard bench` on the realistic scene (`perf_realistic_scene`, 3,619 entities,
3,200 moving) at 320x180, MSAA 1, 20 frames after 3 warm-up, the two builds run in turn four
times. Medians of the four runs' medians, ms:

| | Sim | Extract | Recording | CPU frame |
| --- | --- | --- | --- | --- |
| `main` | 0.44 | 0.68 | 4.39 | 5.51 |
| FRM-5 | 0.36 | 0.71 | 3.43 | 4.50 |

- CPU frame 18% lower, recording 22% lower; runs spread about 0.3 ms. Extraction did not
  change (same code); its gap is noise.
- Every reference image (`cargo test -p engine-render --test render` with
  `SPROUTYARD_REQUIRE_GPU=1`) and the drift hash are unchanged.
- The package's 30% is not reached on this machine. lavapipe allocates for every GPU command
  it records, so wgpu's `finish` and the driver's frees are a fixed share that these changes
  cannot touch; draw bundles for shadow maps (`SPROUTYARD_BUNDLES=1`) and finishing two
  command lists on two threads gave no gain here (decision 0417). Desktop GPU run: OWN-1.
