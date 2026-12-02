# Workstreams and roadmap

Superseded for new work by [ROADMAP.md](ROADMAP.md) (decision 0330). This page is the first
plan, kept as the history of the workstreams below; their open follow-ups are roadmap
packages now, and new work is not added here.

Each workstream is one thread of work for one fresh session. Start with START-HERE.md, then the
docs listed. "Owns" lists what the workstream may edit; touching another workstream's files
needs care (small, additive edits only, mentioned in the session log). Shared files that several
workstreams may append to: `crates/marionette-agent/src/lib.rs` (one line per new ops module),
`crates/marionette-agent/src/engine.rs` (one line per new module in `EngineBuilder::standard`), root `Cargo.toml` (members),
`docs/ai/STATE.md`, `docs/ai/DECISIONS.md`, `docs/ai/reference/` (regenerated).

## Order and parallelism

| ID | Workstream | Can start | Runs alongside |
| --- | --- | --- | --- |
| W1 | Finish line 6 (input, physics, audio, UI) | done | - |
| W2 | Assets A: local import path and Unity importer | now | W1, W5, W7 |
| W3 | Assets B: CC0 pool and CC0 library search | done (decision 0041) | W1, W5, W7 |
| W4 | Assets C: generation with Qwen and Tripo | after W3 and W5 | W6, W7 |
| W5 | Providers (line 7) | done | - |
| W6 | Assets D: Unreal importer (glTF/FBX exports) | done (decision 0029) | - |
| W7 | Scripting spike, TypeScript vs Luau (line 4) | done | - |
| W8 | Six proof scenes (line 9) | now (assets from W3/W4 help) | W6, W7 |
| WP | Performance (budgets, jobs, instanced stereo renderer, factory module) | done, follow-ups open | any |
| WA | Skeletal animation (skins, clips, GPU skinning, blend shapes) | done, follow-ups open | any |
| WJ | Job TypeScript (TS subset compiled to WebAssembly for job bodies) | done, from scenes and scripts too (0070); speed follow-ups open | any |
| W9 | Later (line 10): OpenXR (first part done, decision 0190), AI while playing, inspector | after W8 | - |
| W10 | Porting Unity and Unreal code | done (decision 0020) | any |
| W0 | Owner: create the engine and assets repositories on GitHub | done | - |

After W0: push (with the owner's approval), run CI, verify the drift hash on Linux, update the
UNVERIFIED list in STATE.md.

## W1: finish line 6

- Scope: the "Remaining" list in STATE.md, section "Line 6 in progress".
- Read: ARCHITECTURE.md (tick, determinism, hash), decisions 0011 to 0015.
- Owns: `crates/marionette-input/`, `crates/marionette-physics/`, `crates/marionette-audio/`,
  `crates/marionette-render/src/window.rs`, `crates/marionette-cli/src/render.rs`, new example
  scenes and their input files under `examples/`, new tests in `crates/marionette-cli/tests/`.
- Acceptance: replaying a recorded input file gives the original state hash for the 3D and 2D
  examples, twice; the 3D physics example run 1,000 ticks twice gives the same hash; snapshot at
  tick 500, restore and run to 1,000 equals the uninterrupted run; the headless sound log lists
  the expected sounds at the expected ticks; the UI scene matches its reference (done); build,
  test, clippy, fmt pass; drift hash and existing references unchanged.

## W2: assets A, local import path and Unity importer

Status: done (decision 0018); FBX to glTF conversion added (decision 0027). OBJ conversion,
Unity prefabs, scenes, animation clips and audio are not covered and are listed as later work in STATE.md.

- Scope: the owned library (per-user folder shared across projects, path from configuration,
  never inside the engine repository), the project's own files, and a Unity importer that reads
  Unity project folders and `.unitypackage` archives (models, textures, materials as far as they
  map to glTF PBR). Follow ASSETS-AND-LICENSES.md exactly.
- Read: ASSETS-AND-LICENSES.md, `docs/DESIGN.md` brief item 8a and plan line 8.
- Owns: new modules in `crates/marionette-assets/` (or a new crate marionette-import if it grows
  large; record the choice), a new ops module in `crates/marionette-agent/src/`.
- Acceptance: importing a sample owned asset records its license; engine-locked content and
  undeclared licenses are refused with reasons in the import report; imported assets are never
  accepted by the pool; operations and tests exist for each path.

## W3: assets B, CC0 pool and library search

Status: done (decision 0041). The public pool is `knux3k/marionette-assets` (seeded from
`pool/`, checked by `pool_verify` in its CI); online adapters are tested against scripted answers.

- Scope: the CC0 pool (lives in the assets repository; CC0 only, source recorded), search of
  the project files, owned library and pool in that order, then free CC0 libraries online (Poly
  Haven, ambientCG, Kenney, Quaternius) with license and source recorded.
- Owns: the pool and search modules in `crates/marionette-assets/`, matching operations.
- Acceptance: search returns results in the required order; the pool refuses non-CC0 and owned
  assets; every pooled asset has a source record.
- Must use (from W2): `marionette_import::pool::check` before admitting anything (refuses owned
  assets, their copies and anything with a declaration); `marionette_import::Library` and
  `Library::records()` for the owned-library step of the search (decision 0018).

## W4: assets C, generation

Status: pipeline done offline (decision 0045, guide GENERATION.md): recipes, cache,
provenance, approval, post-processing, network transport behind `net`, per-provider caps,
keys files. Next: first approved live calls for the proof scenes, then `verified: true`;
Tripo auto-rig and rig checks (decimation done, decision 0048).

- Scope: recipes (a generated asset is a recipe plus a cached output keyed by content hash),
  Qwen for images only, Tripo for 3D models, rigging (Tripo auto-rig first for humanoids and
  common animals, agent-scripted Blender otherwise), numeric rig checks, post-processing,
  validation, import.
- Depends on providers (W5, done): add the network transport to `marionette-providers`
  (`http::Transport`), verify each plug-in's format with one approved live call and set
  `verified: true`. Spending needs the user's approval and a spend cap (decision 0019: the cap
  is set by a person only); a generated image is approved before 3D credit is spent.
- Acceptance (plan line 8): three assets rebuilt from recipes, each with license and source.

## W5: providers (line 7)

Status: done (decision 0019). Live calls, the network transport and a local-model provider
come with W4, after the owner approves spending.

- Scope: language, image and 3D provider interfaces; Claude, Qwen and Tripo plug-ins behind
  feature flags; one config file, one switch command; keys from environment variables only;
  local models allowed; a spend cap.
- Owns: a new crate marionette-providers, a new ops module in `crates/marionette-agent/src/`.
- Acceptance: one command swaps a provider; the engine builds and all tests pass with no
  provider configured and no network.

## W6: assets D, Unreal importer

Status: done (decision 0029). Packages (`.uasset`) are diagnosed, not read; levels, Blueprints,
audio and full material graphs are later work (STATE.md).

- Scope: import from the Unreal Editor's glTF/FBX exports with the same license rules as W2.
- Acceptance: as W2, for an Unreal export.

## W7: scripting spike (line 4)

Status: done (decision 0022): TypeScript on QuickJS-ng, crate `crates/marionette-script`.
Follow-ups listed under line 4 in STATE.md.

- Scope: one-week spike, TypeScript against Luau, measured on startup, call cost and reload
  time; the winner gets typed bindings generated from the schema.
- Owns: a new crate marionette-script and its tests; a spike report as a decision record.
- Acceptance: the numbers, and a script change shows in a running session in under 1 second.

## W8: six proof scenes (line 9)

Status: in progress (decision 0050, PROOF-SCENES.md). Games in `games/`; owns `games/`,
`crates/marionette-cli/tests/proof_scenes.rs`, `crates/marionette-cli/tests/game_api.rs`,
`crates/marionette-agent/src/batch.rs`.

- Scope: an FPS, a racing game, a platformer, a top-down 3D game, a top-down 2D game and a 2D
  side-scroller, each built through operations only.
- Acceptance per scene: deterministic headless run with scripted input (same hash twice), its
  tests pass twice with identical results, uses pooled CC0 or recipe-generated assets, holds
  90 frames per second on a mid-range desktop GPU, has a `sim` and a `render` mode in
  `stability/suite.json` that pass fast and long (docs/ai/STABILITY.md).

## W10: porting Unity and Unreal code

Status: done (decision 0020). Guide: PORTING.md.

- Scope: scan Unity C# and Unreal C++/Blueprint-text gameplay code, map every engine concept to
  Marionette with a status, write TypeScript skeletons, convert coordinates.
- Owns: `crates/marionette-port/`, `crates/marionette-agent/src/port.rs`,
  `docs/ai/PORTING.md`.
- Follow-up: keep the tables in step with the script API (flip gaps when features land).

## WP: performance

- Done: decisions 0023 to 0026, `docs/ai/PERFORMANCE.md`.
- Owns: `crates/marionette-jobs`, `examples/factory` (module, benchmark, budgets, proofs;
  decision 0290), `crates/marionette-agent/src/perf.rs`.
- Follow-ups: frustum culling, persistent instance buffers, leaner extract, separate sim rate;
  a typed TypeScript subset compiled to WASM for job bodies (now WJ).

## WJ: job TypeScript

- Done (decision 0030, `docs/ai/JOBS-TS.md`): crate `crates/marionette-jobs-ts` (compiler,
  runtime, `JobLibrary` hot reload), operations `jobs_check`, `jobs_run`, `jobs_types`,
  `examples/jobs/particles.job.ts`, benchmark example `jobs_ts_bench`.
- Owns: `crates/marionette-jobs-ts`, `crates/marionette-agent/src/jobs_ts.rs`,
  `crates/marionette-cli/tests/jobs_ts_e2e.rs`, `crates/marionette-cli/tests/job_scenes.rs`,
  `crates/marionette-core/src/jobdata.rs`, `examples/jobs/`, `examples/swarm.*`,
  `docs/ai/JOBS-TS.md`.
- Done (decision 0070): `JobData` (core), `JobSchedule` and `JobsModule`
  (`crates/marionette-jobs-ts/src/scene.rs`), `engine.jobs` in scripts, `JobDraw`, operation
  `jobs_reload`, `examples/swarm.scene.json`, `crates/marionette-cli/tests/job_scenes.rs`.
- Next: an unchecked option per schedule step; loop versioning to drop index checks in counted
  loops; SIMD for simple loops; zero-copy arrays in shared WebAssembly memory; a low-poly
  sphere primitive for `JobDraw`.

## WA: skeletal animation

- Done: decision 0028.
- Owns: `crates/marionette-anim`, `crates/marionette-assets/src/rig.rs`,
  `crates/marionette-render/src/skinning.rs`, `crates/marionette-render/src/shaders/skinned.wgsl`,
  `crates/marionette-agent/src/anim.rs`, `crates/marionette-cli/tests/animation.rs`,
  `examples/animation.scene.json`, `examples/assets/puppet.glb`, `examples/scripts/greeter.ts`.
- Follow-ups: root motion, additive layers and bone masks, animation events at key times, IK,
  FBX blend shapes in the converter, a real rigged CC0 character in the proof scenes (W8).

## W9: later (line 10)

OpenXR module (VR optional, never required): done in its first form (decision 0190,
`marionette xr`); open: multiview, depth for reprojection, a headset-worn check. An
optional AI-while-playing module (off by default, with budgets and a scripted fallback), a
read-only inspector.
