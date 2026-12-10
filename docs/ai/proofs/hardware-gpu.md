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

## 2026-12-10, main at `8ba97c1a`

Same machine class and method. Settles TWO-2 and WLD-3 frame time and REN-2 cost; TLS-3
stays pending (its overlay was not seen). Also in this build: WLD-10, WLD-2, AST-8, ANI-4.

- Stability, fast, three runs of 124 modes: all 51 render modes pass each time. Over budget
  are CPU sim ticks only: `kit-enemies-crowd` every time and once more alone (p99 22.5 to
  23.2 ms, limit 20): open. `starter-arena` once of three, again alone (2.8 and 2.2 ms,
  limit 2). `world-cells` once (13.7 ms, limit 2), then 1.1 ms alone.
- Stability, long, seed 100: the 51 render modes at 18,000 frames all pass, 0 late
  pipelines, most heap growth 4.5 MiB, worst p99 6.4 ms (`fluid-surfaces-render`, max 9.7).
  The headless modes ran for 45 minutes from the 23rd on: 7 passed, `kit-weapons-crowd` was
  cut at tick 204,395 of 216,000 and 65 others did not run.
- `perf_suite`: 0 errors, the four factory cases skipped. Render p50 / p99 ms: showcase
  0.42 / 0.93, looks 1.09 / 1.55, lighting 0.55 / 0.87, sprites 0.41 / 0.61, animation 0.61 /
  1.07, job swarm 1.16 / 2.28, crystal ward 1.07 / 1.93.
- `engine-render` tests with `SPROUTYARD_REQUIRE_GPU=1`: everything passes except reference
  images, 26 of 31 comparisons within tolerance. Over (limit 1%): `edges-plain`, `-1x` and
  `-specular` 1.04%, `edges-post` 1.15%, `surfaces` 1.62%. `edges-plain` and `surfaces` look
  the same as their references by eye; the other three were not looked at. Image tests in
  other crates were not run.
- Every top-level example with a camera (61), 1080p and `--headset`: all within 11.1 ms.
  Slowest: `nav-crowd-10k` (p99 10.0 ms in the headset) and `raytracing` (8.2 ms).

New since the last run, p50 ms (frame and GPU passes):

| Scene | 1080p frame | 1080p GPU | Headset frame | Headset GPU |
| --- | --- | --- | --- | --- |
| edges | 0.62 | 0.30 | 1.55 | 1.14 |
| fluid-surfaces | 2.25 | 0.19 | 3.07 | 0.79 |
| fluid-terrain | 1.00 | 0.18 | 1.57 | 0.66 |
| hands | 0.39 | 0.06 | 0.65 | 0.25 |
| knight-crowd | 0.77 | 0.37 | 2.02 | 1.52 |
| knight-ik | 0.66 | 0.23 | 1.38 | 0.87 |
| lines | 0.47 | 0.11 | 1.06 | 0.29 |
| nav-crowd-10k | 7.23 | 5.01 | 7.95 | 5.59 |
| nav-passing-crowd | 1.74 | 0.12 | 2.08 | 0.52 |
| path-track | 1.00 | 0.27 | 1.77 | 0.43 |
| placed-assets | 0.53 | 0.14 | 1.08 | 0.31 |
| sprite-walk | 0.42 | 0.06 | 0.76 | 0.16 |
| terrain-valley | 1.07 | 0.36 | 1.96 | 1.16 |
| wind | 0.49 | 0.06 | 0.75 | 0.25 |
