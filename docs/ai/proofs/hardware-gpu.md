# Proofs: owner session OWN-1, hardware GPU pass

Each run of owner session OWN-1 ([roadmap/owner.md](../roadmap/owner.md)) on a hardware GPU:
the stability suite (fast, then long), `perf_suite`, the reference images and each new look.
Offscreen, no window, no sound. Machine class only: one desktop GPU (the RTX 2080 named in
UNVERIFIED.md, Vulkan) with an 8-core desktop CPU, release build.

## 2026-12-06, main at `c9cbfc6`

Waiting packages it settles: UI-1, REN-0, REN-1, REN-3, REN-5, REN-8, REN-10, REN-12,
REN-13, FRM-2 (its hardware measurement), FRM-3 and FRM-7 timings, WLD-1's render mode,
TWO-1's frame time.

- Stability, fast (`SPROUTYARD_REQUIRE_GPU=1 sproutyard stability`), three runs: 83 of 83
  modes pass each time, frame budgets checked (`frame_budget_checked` on every render mode),
  0 late pipelines. Worst render-mode p99 frame: 3.7 ms (`render-3d-raytracing`), budget
  11.1 ms.
- Stability, long, seed 100, one seed: the 43 render modes at 18,000 frames each
  : all 43 pass, report complete, 0 late pipelines, most heap growth
  1.4 MiB (limit 32), worst p99 frame 3.8 ms (`render-3d-sky-day`, max 6.5 ms). The plain `--long` run spends its first 45 minutes on the 23 headless
  modes before any render mode (all 23 passed; `scene-add-cycle` cut by the time limit at
  tick 204,225 of 216,000; most heap growth 6.1 MiB, limit 32), so the render modes were run
  on their own with `--mode`.
- Reference images (`cargo test --release -p engine-render`, `SPROUTYARD_REQUIRE_GPU=1`):
  every test binary green except `matches_reference_images`, which stops at `surfaces`:
  1.6% of pixels over the threshold (limit 1%), mean 0.95/255, max 82. The differences sit
  on the checker edges of the textured surfaces (texture sampling differs from lavapipe);
  the picture shows no visible fault. All 17 other references are within tolerance (most
  pixels over threshold: showcase 0.39%). With that one check skipped locally, 197 render
  tests pass and none fails (sky, post effects, fog, debug views, fonts, particles,
  materials, warm-up). Open: REN-12's reference needs a tolerance or texture choice that
  holds on both GPUs.
- `perf_suite` (`{"label":"own1","lock":...}`): 0 errors; the four factory cases are skipped
  as designed (they need `factory-bench`). Render cases at 1920x1080, MSAA 4, frame p50 /
  p99 ms: showcase 0.40 / 1.55, looks 1.06 / 2.71, lighting 0.53 / 0.80, sprites 0.38 /
  0.57, animation 0.59 / 0.89, job swarm 1.29 / 2.03, crystal ward 0.90 / 1.92.
- Pipelines at start (FRM-2, decision 0412): sum of `first_frame_ms` over the render modes
  of the fast suite, 8.7 s on the first run after the build and 1.6 to 1.7 s on the next
  two, with the driver's own shader cache. Raytracing alone 4.1 s to 0.14 s, game shaders
  1.9 s to 0.08 s. A wgpu pipeline cache on disk could only gain inside the remaining 1.7 s,
  most of which is the four proof games' loading (about 0.2 s each, the same on every run).

Each look, `sproutyard bench examples/<scene>.scene.json --frames 300 --gpu-passes`
(in flight 1, so frame = CPU + GPU), frame p50 ms and the sum of timed GPU passes, at
1920x1080 and with `--headset` (2 x 2160x2160). Every case within the 11.1 ms budget.

| Scene (package) | 1080p frame | 1080p GPU | Headset frame | Headset GPU |
| --- | --- | --- | --- | --- |
| showcase (base) | 0.43 | 0.13 | 0.90 | 0.52 |
| many-lights (REN-1) | 1.20 | 0.26 | 2.33 | 1.19 |
| materials (REN-3) | 0.57 | 0.25 | 1.45 | 1.04 |
| post-effects (REN-5) | 1.58 | 0.51 | 4.19 | 1.07 |
| sky-day (REN-8) | 0.56 | 0.23 | 1.42 | 1.00 |
| sky-shader (REN-8) | 0.43 | 0.14 | 1.03 | 0.66 |
| fog-valley (REN-10) | 0.61 | 0.30 | 1.57 | 1.18 |
| surfaces (REN-12) | 0.49 | 0.16 | 1.11 | 0.67 |
| particles (REN-13) | 0.92 | 0.35 | 2.45 | 0.64 |
| particles-weather (REN-13) | 0.49 | 0.19 | 1.12 | 0.71 |
| particles-effects (REN-13) | 0.79 | 0.23 | 2.14 | 0.50 |
| ui-fonts (UI-1) | 0.38 | 0.05 | 0.73 | 0.13 |
| primitives (WLD-1) | 0.40 | 0.12 | 0.90 | 0.52 |
| tile-keeper (TWO-1) | 0.57 | 0.10 | 1.04 | 0.23 |
| cameras-split (FRM-3) | 0.67 | 0.12 | 1.24 | 0.39 |
| looks | 1.17 | 0.39 | 2.97 | 0.76 |

- `sky-day` has a p99 of 3.6 ms against a p50 of 0.56 (1080p; 4.4 against 1.4 in the
  headset): a few slow frames, most likely the sky's periodic update. Within budget, worth a
  look in REN-8's follow-up.
- Post effects in the headset wait 3.3 ms on the GPU while the timed passes add up to
  1.1 ms: some post passes are not timed by `--gpu-passes`.
- Not covered here: AMD, Intel and Apple GPUs; a real window; a worn headset (OWN-3); FRM-7's
  debug views were checked by their tests only, not timed.

## 2026-12-11, main at `9b2176c`

Same machine class (one desktop GPU, 8-core CPU, Windows, release build, offscreen unless
said). Waiting packages it settles: FRM-5, FRM-6, AST-16, PHY-16, REN-9, REN-14, WLD-5,
WLD-15, and the game-building test.

### FRM-5 Less CPU per frame: FAIL (no measurable gain), kept

`sproutyard bench` on `perf_realistic_scene` (3,619 entities, 3,200 moving, 17.9 M
triangles; texture_size 512), 100 frames after 10 warm-up, in flight 1. Builds `0400807`
(main before FRM-5, PR 353) and `9b2176c`, run in turn four times; medians of the four
runs' p50 phases, ms:

| Size | Build | Sim | Extract | Recording | CPU frame | GPU wait | Frame p50 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 320x180, MSAA 1 | before | 0.32 | 1.05 | 3.89 | 5.26 | 4.08 | 9.54 |
| 320x180, MSAA 1 | main | 0.29 | 1.07 | 3.89 | 5.25 | 4.00 | 9.35 |
| 320x180, MSAA 1 | main + `SPROUTYARD_BUNDLES=1` | 0.28 | 1.05 | 3.96 | 5.26 | 4.07 | 9.45 |
| 1920x1080, MSAA 4 | before | 0.32 | 1.04 | 3.87 | 5.23 | 5.78 | 11.21 |
| 1920x1080, MSAA 4 | main | 0.28 | 1.04 | 3.90 | 5.21 | 5.94 | 11.18 |
| 1920x1080, MSAA 4 | main + `SPROUTYARD_BUNDLES=1` | 0.28 | 1.06 | 3.98 | 5.32 | 5.98 | 11.30 |

- CPU frame 0 to 0.4% lower, not 30%. Recording is unchanged (3.9 ms); only sim fell (0.03
  to 0.04 ms). Runs spread about 0.1 ms.
- Draw bundles give no gain here either (recording +0.07 to 0.08 ms): keep them off.
- Caveat: `main` also carries later packages (FRM-6 culling adds about 0.1 ms of CPU), so
  FRM-5's own change may be partly masked, but a 30% cut would show.
- Choices (b) to (d) of FRM-5's Settled line are open again. Owner priority: within budget
  the work stays as is; a later performance pass takes them up.

### FRM-6 Not drawing what is hidden: FAIL on frame gain, correctness passes, kept

`cargo test --release -p engine-render --test occlusion -- --include-ignored`
(`SPROUTYARD_REQUIRE_GPU=1`): 3 of 3 pass, pixel-equal on and off. Measurement: 320x180
frame median 0.49 ms off, 0.56 on; 1280x720 2.65 off, 2.68 on; culling 0.10 ms a frame. The
185-instance building is too cheap for occlusion to pay back its cost on this GPU; the
lavapipe gain (12.3 to 9.8 ms) does not carry over. A heavier scene is needed to judge.

### AST-16 `sproutyard view` on a real screen: PASS

`sproutyard view examples/assets/generated/placed_robot.glb --frames 400`: the window opened
(title `<model> - sproutyard view`), drew the model lit on the checker floor, closed itself
after 400 frames and printed its JSON line (mode lit, no problem, no verdicts). Not checked:
wireframe on a GPU without line drawing (this one has it); key and mouse input.

### PHY-16 A GPU frame with 100 freed pieces: PASS

Seven copies of the structures house, each broken whole at tick 5 and blasted at tick 6 (a
local bench scene, not committed): 112 `structure_piece_freed`, 112 `StructurePiece`, 0
structure or script errors. Bench from tick 8, 300 frames, `--gpu-passes`: 1080p p50 1.52 /
p99 2.89 ms (main pass 0.19 ms GPU); headset p50 2.32 / p99 3.31 ms (stereo main pass 0.98
ms). The plain `structures` example: 1080p 0.67 / 1.72, headset 1.45 / 2.41.

### Each new look, 300 frames, `--gpu-passes`: PASS (all within 11.1 ms)

Frame p50 / p99 ms, and timed GPU passes (p50 ms):

| Scene (package) | 1080p p50 / p99 | 1080p GPU | Headset p50 / p99 | Headset GPU |
| --- | --- | --- | --- | --- |
| see-through (REN-9) | 0.71 / 1.01 | main 0.15, see-through copy 0.14, depth copy 0.006 | 1.71 / 2.10 | main 0.28, copy 0.27, depth 0.010 |
| see-through-crossing (REN-9) | 0.68 / 1.00 | main 0.12, copies 0.06 + 0.06 | 1.89 / 2.55 | main 0.29, copies 0.14 + 0.16 |
| clouds, rain, cover 0.45 (REN-14) | 0.89 / 3.90 | main 0.44, roof map 0.003 | 2.43 / 5.38 | main 0.92, roof map 0.003 |
| water (WLD-5) | 1.00 / 1.33 | main 0.20, see-through copy 0.35 | 2.56 / 3.16 | main 0.35, copy 0.60 |
| round-world world (WLD-15) | 0.78 / 1.32 | main 0.26 | 1.54 / 1.90 | stereo main 0.88 |
| round-world whole (WLD-15) | 0.64 / 0.70 | main 0.13 | 1.27 / 1.56 | stereo main 0.64 |
| planet (WLD-15) | 0.61 / 0.68 | main 0.07 | 1.17 / 1.91 | stereo main 0.45 |
| showcase (base) | 0.46 / 0.72 | main 0.13 | 1.03 / 1.16 | stereo main 0.60 |

- REN-9: the copies cost 0.14 ms (1080p) and 0.27 ms (headset), against 8 to 16 ms on
  lavapipe.
- REN-14: the whole main pass with clouds and rain is 0.92 ms in the headset, so the clouds'
  share is under the 1 ms target. Clouds' p99 is 4 to 4.5x its p50: a few slow frames, worth
  a look. Snow not measured (no snow example); `weather-front` has no camera and cannot be
  benched.
- WLD-5: the refraction copy is the largest pass (0.35 / 0.60 ms), well within budget.
- WLD-15: one max of 8.5 ms in `world` headset frames (p99 1.9), likely a load hitch.

### Game-building test: PASS

- `sproutyard make "a 3d maze where a moth collects lanterns and avoids bats" --yes`: a 3d
  maze in 8.6 s; autopilot wins in 29.1 s of game time (seed 4778); tests 4 passed, 0
  failed; placeholders for player, enemy, pickup, goal, wall.
- Headless run of 600 ticks and a GPU screenshot at tick 300: fine.
- `sproutyard package <game> --target windows-x64`: built in 324 s (469 crates), 41 files,
  64.9 MB binary, 22.4 MB zip, headless smoke passed, no warnings. Linux, Steam Deck and
  Steam Frame targets need zig and cargo-zigbuild here, absent.
- The packaged exe started with no arguments: window, title menu (New game, Load game,
  Settings) drawn, log names the RTX 2080 (Vulkan), no errors; closed with the window's
  close after about 7 s, no crash report.
