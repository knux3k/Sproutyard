# 0412: Pipeline warm-up and the late-pipeline count

Date: 2026-12-03. Status: accepted. Focuses 3 (performance), 4 (graphics), 1 (modularity).
Roadmap package FRM-2.

## Context

Lit, skinned and particle pipelines come in variants (one- or two-sided, opaque or blended,
final, floating-point or stereo target; decision 0280). Each variant was made the first
time a frame drew it, inside the recording of that frame. A material fading out, a
two-sided model streamed in, a smoke plume or the ray tracing set appearing in play stopped
that frame for a driver compile: on a headset one long frame is worse than a low average.
Nothing counted those pipelines, so a game could not tell a compile from any other hitch.
Pipelines were made with `device.create_render_pipeline` in a dozen files.

## Options

1. Make every variant of every pipeline when the renderer starts. No thinking needed, but
   every renderer (tests, screenshots, tools) pays for variants it never draws: about 16
   more lit pipelines, a second or more on a software renderer.
2. Make the variants the scene's data can need, before they are drawn, and count every
   pipeline made after warm-up so the gaps show.
3. Only count. Honest, but leaves the hitch.

## Decision

Option 2.

- Every pipeline is made through one `PipelineMaker` (`crates/marionette-render/src/
  pipeline_maker.rs`), held in the renderer's shared state; lazy builders keep a clone. It
  counts what it makes. A test fails when a file of the crate calls
  `create_render_pipeline` itself.
- `prepare` asks for variants ahead of drawing (`renderer/warm.rs`): for every part of every
  loaded model its own variant and the blended variant of the same sidedness (a `Material`
  override with a see-through color blends any part); every particle emitter's blend mode
  in the frame; into the final target, the floating-point target while the frame has bloom
  or probes, and the stereo target once a frame was drawn with both eyes in one pass. When
  the ray tracing set is made (in the first frame that asks for it) its wanted variants are
  made right then. State is a few bit masks; nothing is walked unless the model cache grew.
- Pipelines made in the first frame (its `prepare` and recording) or inside
  `Renderer::warm_up(frame)` are warm-up. Every other one is late:
  `Renderer::late_pipelines()`, `observe_stats.late_pipelines` (the session's screenshot
  renderer), the stability report (`late_pipelines`, `first_frame_ms`; `frame.max_ms` is the
  worst frame after warm-up), the window's frame numbers (`late_pipelines`) and the headset
  report.
- `warm_up(frame)` is for a loading pause: it loads everything the frame draws, waits for
  background decodes and makes every pipeline the frame can need.
- Models decoded in the background (decision 0068) upload under a time budget per frame,
  `UPLOAD_BUDGET` (2 ms, `set_upload_budget`); at least one model goes per frame, the rest
  wait in the loader's channel.
- No disk cache of compiled pipelines yet. wgpu makes one only through an `unsafe` call
  (`Device::create_pipeline_cache`), which needs the owner's review (CODE-RULES.md rule 1).
  Measured on the software renderer (five example scenes, three runs each, first frames
  from a cold start): 6.3 s with no cache, 5.8 s with wgpu's cache (the driver kept 96
  bytes: within noise), 1.9 s with the driver's own shader cache. The part waits for a
  hardware measurement and that review.

## Consequences

- No example scene the render crate can load alone makes a pipeline after its first frame
  over 180 ticks on the software renderer; before this change the same was true of those
  static scenes, so the gain is in scenes that change in play (tests in
  `crates/marionette-render/tests/warm_up.rs`).
- A scene costs about one more pipeline at start (the blended variant of its sidedness).
- `state_hash` cannot change: the renderer never writes the world.
- Not foreseen, and so counted when they happen: a particle emitter that first appears in
  play (call `warm_up` at a loading pause), a game shader first used in play, bloom turned
  on in play, models named only by prefabs until they spawn, a model replaced in place by an
  asset reload. Sprite and UI images still load the frame they are first drawn.
- `OpenXR`'s vignette pipeline is made by its own crate at session start and not counted.
