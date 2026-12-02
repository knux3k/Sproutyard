# 0405: Renderer split into one file per pass

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance: unchanged). Roadmap package REN-0.

## Context

`crates/marionette-render/src/renderer.rs` was 4,347 lines: set-up, the model and image
caches, and every pass in one 1,440-line `record` function. Every rendering package adds or
changes a pass, so packages built in parallel would all conflict there, and an agent had to
read the whole file to change one pass.

## Options

1. Passes as trait objects in a list (`Vec<Box<dyn Pass>>`). A pass is added without touching
   the list's code, but every pass needs the same borrow of the renderer, which the prepare
   steps cannot share (they hold borrows of the model cache while others write their own
   buffers), and the project's code rules prefer plain functions to `dyn`.
2. One file per pass with plain functions, the order kept as a short list of calls. Each
   prepare step gets exactly the fields it uses; draws get `&Renderer` and the frame plan.
3. Keep one file and split only `record` into methods. Smaller conflicts, but the file stays
   over 3,000 lines.

## Decision

Option 2.

- Files under `crates/marionette-render/src/renderer/`: `shared.rs` (device, layouts, view and
  lights buffers in one plain struct `Shared`, buffer helpers), `models.rs` (model cache,
  loader, upload), `images.rs` (image cache, texture upload), `pipelines.rs` (lit, sky and
  depth pipelines), `meshes.rs` (draw calls and `MeshCalls`, skinned draws), and one file per
  pass: `views.rs`, `traced.rs` (ray tracing), `lights.rs` (group 1, environment, probes),
  `shadows.rs`, `opaque.rs`, `see_through.rs`, `prepass.rs`, `sky.rs`, `particles_pass.rs`,
  `sprites.rs`, `panels.rs` (world-space quads), `ui.rs`, `stereo.rs` (single-pass stereo),
  `post_chain.rs` (render scale, foveation, bloom; the per-view render passes). The read-back
  of finished images was already apart (`gpu.rs`).
- Entry points: `prepare` (the frame's CPU work and uploads) and `draw` (records into a render
  pass, signature `(r: &Renderer, plan: &FramePlan, pass, at: &At, stats)`). A pass with no
  per-frame CPU work has only `draw`.
- The pass list is at the end of `renderer.rs`: `Renderer::record` runs every prepare step in
  order, builds a `FramePlan` (what the draws read: plain borrows), then draws shadows, the
  stereo pass or each view; `draw_world` lists what a view's world target gets (foveation
  mask, prepass, opaque, sky, see-through, particles) and `draw_overlay` what the final
  target gets over it (sprites, panels). One list serves the HDR target, the final target and
  both eyes, so the three copies of the world drawing in the old `record` became one.
- A pass added in a test (`renderer/test_pass.rs`, compiled only for tests) is one file and one
  line in `draw_world`; its unit test shows it draws, costs one draw call, and changes
  nothing when off.
- Nothing else changes: the same GPU commands in the same order. Two harmless differences:
  group 1 is rebuilt at most once per frame when shadow maps are replaced (was once per
  replacement), and the three light-view uniform loops became one helper.

## Consequences

- Largest file in the render crate: `renderer.rs` at about 750 lines (budget 1,500).
- Rendering packages can run side by side; they meet only in the pass list.
