# 0906: The headset draws both eyes in one pass

Date: 2026-12-25. Status: accepted. On decisions 0190 (OpenXR), 0285 (single-pass stereo),
0286 (camera shots) and 0412 (warm-up). Focuses 3 (performance) and 4 (graphics).

## Why the headset drew a pass per eye

Never wired up, in three places:

- The OpenXR device asked wgpu only for block-compressed textures, so `MULTIVIEW` and
  `MULTISAMPLE_ARRAY` were never on and `Renderer::single_pass_stereo()` was false there.
- One single-layer swapchain per eye; a multiview pass needs a two-layer target.
- The loop called `render_views_ui` with the eyes and camera shots, never `render_stereo`,
  which took exactly two views and no shots.

Culling was not the reason: one culler already tests every instance against all views of a
frame (the union of the frusta), and shadows, instance data and lights were already done once
per frame. A pass per eye recorded each eye's draws and ran its own render pass.

## Decision

1. The OpenXR device asks for `MULTIVIEW` and `MULTISAMPLE_ARRAY` where the GPU has them, with
   at most two views.
2. Where the device can, the loop makes one two-layer swapchain (array size 2, layer per eye in
   the projection layer). A runtime that refuses one gets a swapchain per eye with transfer
   usage: the pass resolves into the engine's two-layer image and each layer is copied into its
   eye's image. Otherwise (no multiview, or `SPROUTYARD_SINGLE_PASS_STEREO=0`) a swapchain and
   a pass per eye as before. The reason is written once to standard error and the run's report
   says `stereo` (`one_pass`, `one_pass_copied`, `pass_per_eye`), `stereo_note` and
   `frames_one_pass`. A frame one pass does not cover (bloom, render scale, screen UI and the
   rest of 0285's list) still draws a pass per eye, told once.
3. `engine_openxr::EyeImages` holds the attachments and the runtime's images and draws both
   eyes; it knows nothing of OpenXR, so tests and measurements draw the loop's path into plain
   textures.
4. `Renderer::render_stereo_shots`: camera shots after the eyes get a pass each and no longer
   force the eyes into two passes.
5. `Renderer::warm_stereo`: the loop asks warm-up for the stereo pipelines before the first
   frame (without it, 5 late pipelines in the simulated headset run).
6. Both eyes share one size: the larger recommended side of the two, within both maxima
   (runtimes recommend one size for both eyes; one two-layer image needs it).

Per-eye projection, the near and far planes and the vignette stay as they were.

## Results (cloud container, lavapipe, release)

- Pictures: each eye of one pass, into a two-layer image and copied, equals a pass per eye
  (largest difference 0) on the material scene, a camera shot, the bloom fallback and a busy
  grid with 194 culled instances (same instances and culled counts).
- Simulated headset (Monado 21, 896x1007 per eye, 4x MSAA, 120 frames): 119 of 119 rendered
  frames in one pass, 0 late pipelines, session focused and exiting cleanly.
- Busy scene (lighting example plus a 40 by 40 grid of shapes and models), 2480x2480 per eye,
  4x MSAA, 60 frames, two runs each, median (10th to 90th percentile):
  - CPU prepare and record: pass per eye 0.84 (0.74 to 0.93) and 1.10 (0.94 to 1.46) ms; one
    pass 0.93 (0.82 to 1.10) and 0.97 (0.85 to 1.37) ms. No change beyond the spread: the
    renderer instances its draws (102 draw calls to 68) and already shared the per-frame work.
  - GPU main pass(es), pass timer: pass per eye 940 (892 to 971) and 973 (923 to 1017) ms; one
    pass 1165 (1118 to 1231) and 1159 (1102 to 1212) ms, about 20 % slower. Lavapipe is a
    software rasterizer, so this ratio says nothing about a hardware GPU, where multiview is
    meant to share vertex work and pass setup. Unmeasured on hardware:
    if a card shows the same, `SPROUTYARD_SINGLE_PASS_STEREO=0` turns it off and the default
    should be revisited.

## Tests

`crates/engine-openxr/tests/eyes.rs` (GPU, `SPROUTYARD_REQUIRE_GPU`); the ignored
`measure_one_pass_against_a_pass_per_eye` gives the numbers above
(`SPROUTYARD_XR_BENCH_SIZE`, `SPROUTYARD_XR_BENCH_FRAMES`, `SPROUTYARD_XR_BENCH_SCENE`).
The copied path ran on plain textures only: no runtime here refuses a two-layer swapchain.
