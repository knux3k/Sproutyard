# 0387: One occlusion image for every view, and two passes in stereo

Date: 2026-12-10. Status: accepted. Focuses 3 (performance), 4 (graphics), 1 (modularity).
Roadmap package REN-4.

## Context

A frame can have several views: two eyes, split screen, camera shots (decision 0286),
views at render scale (decisions 0081, 0082). The lit shader reads the occlusion through
the lights group, which is bound once per frame, not per view. Single-pass stereo (decision
0285) draws both eyes in one render pass, so nothing can run between the eyes.

## Options

1. An image per view, and a lights group per view.
2. One image array with a layer per view, picked by an index in the view uniform.
3. One set of images for the frame, sized for its largest world image, each view stretched
   over all of it, filled right before that view's world pass. The command encoder keeps
   the order, so each view reads its own result before the next view overwrites it.

## Decision

Option 3. The lit shader finds its texel from the projected world position, so it needs
no size or index per view, and memory is one set of half-size images whatever the number of
views. A view smaller than the largest is drawn at the same image size (a little more
occlusion detail than it needs); a view of another shape gets texels that are not square,
which the edge-aware upsample hides.

Single-pass stereo steps aside while occlusion is on: each eye gets its own pass, as with
bloom, post anti-aliasing and render scale. Supporting it in one pass would need a
two-layer image and per-eye passes anyway.

## Consequences

- Occlusion works in every eye, split view and shot, and with render scale and
  foveation (it is sized from the internal image).
- A headset frame with occlusion records its draws twice instead of once: CPU cost, not GPU
  cost. Recorded in RENDER-COST.md with the quality levels.
- Probe captures (decision 0092) draw without occlusion.
