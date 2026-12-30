# 0995: Solid materials draw with a shader that never discards

Date: 2026-12-30. Status: proposed (waits for a timing on a graphics card).

## Problem

Cut-out materials (decision 0280) had no pipeline of their own: the one lit shader ended a pixel
with `discard` when its alpha was under the material's cutoff, which is 0 for every other
material. The test never fires there, but the instruction alone tells a graphics card that the
shader may drop pixels, and many then write depth only after it ran.

## Decision

- `fs_solid` is the lit shader without the cutoff test. Opaque materials without a cutoff draw
  with it, static and skinned, with ray tracing and with both eyes in one pass.
- Cut-out materials get a variant bit, `CUT`, and draw with the shader as it was. Under
  `AntiAliasing.cutouts` they draw with the coverage variant, as before. Warm-up makes the
  variant with the model that needs it.
- Blended materials keep the test. They write no depth, so there is nothing to gain.
- Crowds keep it too: their shader drops pixels to fade between levels.
- Game shaders keep it: one may set the alpha below zero to hide a pixel. `// @own_material`
  (decision 0994) leaves it out for those that ask.

Rejected: a pipeline constant (`override`) in place of a second entry point. It makes the same
number of pipelines, and every other variant here is told apart by its entry point.

## Cost

One more pipeline per target for each kind of mesh (static, skinned) and sidedness that has a
cut-out material. Scenes without cut-outs make as many as before.

## Result

The pictures of the 104 example scenes that have a camera are the same to the byte.

On Linux's software adapter there is no gain: 24 view-filling cubes, nearest first, took 443 ms a
frame against 455 (`cost_of_hidden_solid_pixels`, by hand), which is within what runs differ by.
That adapter runs a hidden pixel's image reads all the same. Whether a graphics card gains is not
measured yet. If none does, this should be taken out again: it is a variant to keep for nothing.

## The four focuses

Modularity and context: nothing to learn or set. Performance: above. Graphics: unchanged.
