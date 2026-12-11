# 0417: Draw bundles kept off until hardware shows them paying; one command list

Date: 2026-12-11. Status: accepted. Focuses 3 (performance), 1 (modularity). Roadmap
package FRM-5.

## Context

wgpu checks and translates every recorded command when a command buffer is finished: about
1.3 ms of the benchmark's main thread on the cloud machine, a quarter of its CPU time per
frame. Two ways to cut it were open: replay prepared commands (render bundles), and turn
several command lists into GPU commands at once on different threads.

## Options

1. Render bundles of indirect draws for shadow maps: pipelines, groups and buffers in the
   bundle, the instance counts in a small argument buffer written each frame, the bundle
   replayed while the commands stay the same.
2. Shadow maps and views recorded into two command lists of the renderer's own, finished on
   two threads, submitted by the renderer.
3. Neither.

## Decision

Option 1 is built (`renderer/bundles.rs`) but off by default: `SPROUTYARD_BUNDLES=1` or
`Renderer::set_draw_bundles(true)` turns it on where the device has
`INDIRECT_FIRST_INSTANCE`. Option 2 is not kept.

- Bundles replayed every frame on the benchmark (made on the second frame a pass's commands
  repeat, empty draws left out as when drawing directly, at most 24 kept), and the test
  `draw_bundles_leave_the_image_unchanged` shows the same pixels, draw counts and shadow
  instances as direct drawing over moving and vanishing casters. But on the software GPU the
  driver's own per-command work (an allocation per command) is most of `finish`, and replay
  pays it too: alternating runs measured no gain (record 4.15, 3.99, 4.06 ms direct against
  4.22, 4.19, 4.23 bundled). On a hardware driver wgpu's own checks are a larger share; the
  hardware run (OWN-1) compares `bench` with and without `SPROUTYARD_BUNDLES=1` and decides
  whether it becomes the default or is removed.
- Two lists finished on two threads: each took longer than alone (the views' list 0.4 ms to
  0.8 ms) and the frame was no faster; it also needed the renderer to submit, or every
  caller to submit its lists. Dropped.

## Consequences

- Nothing changes by default; the code stays small and behind one switch, with its test.
- The device is asked for `INDIRECT_FIRST_INSTANCE` where the adapter has it.
