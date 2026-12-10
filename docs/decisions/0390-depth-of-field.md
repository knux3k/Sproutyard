# 0390: Depth of field as a gather at half size, near and far apart

Date: 2026-12-10. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity).
Roadmap package REN-6.

## Context

A camera lens is sharp at one distance; nearer and farther things blur. Games use it for
photo modes, cut scenes, menus over a blurred world and to steer the eye. The blur must not
make a sharp subject's colour leak into the blurred background behind it (a halo), while a
blurred foreground must spread over what is behind it, as a real lens does. It must cost
nothing when off, work in each eye of a headset, with multisampling and with render scale.

The renderer had the parts it needs: the HDR path (bloom, post effects) draws the world
into a floating-point image before the final pass, and the post shader path (decision 0389)
already draws it into an image of its own with a depth the shader can read.

## Options

1. Scatter: one sprite per pixel, sized by its blur. Correct, but costs a draw per pixel and
   does not run well on the tile GPUs of standalone headsets.
2. A separable blur by blur size. Cheap, but a separable blur cannot keep sharp foreground
   out of a blurred background without many passes.
3. A gather at half size: each pixel takes a fixed disc of samples and keeps a sample only
   when that sample's own blur reaches it (scatter as gather), into two images: the far
   field, which skips samples nearer than the lens's focus, and the near field with how much
   of the pixel it covers. A full-size pass blends the sharp image, the far field by the
   pixel's own blur, and the near field over both.

## Decision

Option 3, as a pass of its own (`renderer/depth_of_field.rs`, `shaders/depth_of_field.wgsl`)
that runs between the world and bloom on the HDR path.

- Resource `DepthOfField { focus_distance, aperture, max_blur }`. Blur radius in pixels at
  1080 rows = `aperture * |1 - focus_distance / distance|`, capped at `max_blur`: the far
  blur tends to `aperture`, the near blur grows quickly and is capped. Pixel sizes scale
  with the image height, so a screenshot at 4K and a window at 720p look alike. Neutral:
  `aperture` 0 or `max_blur` 0, which leaves it out (same pixels, no cost).
- Distance comes from the view's own projection (any perspective, off-axis eye or
  orthographic camera), so each eye focuses at the same metres.
- The world goes to the pass's own image and a depth it can read; with a post shader the
  world goes to that shader's images, the shader writes the pass's image, and the pass reads
  the shader's depth. The result is written to the HDR image that bloom, auto exposure and
  the effects read, so the order is: world, post shader, depth of field, bloom, effects.
- 48 samples on a disc rotated per pixel by a fixed pattern (no time input), so references
  are stable and wide blurs show fine grain instead of rings.
- Turning it on takes the HDR path, so single-pass stereo steps aside, as with bloom.

## Consequences

- Off costs nothing and changes no pixel. On, it costs three full-screen passes (two at a
  quarter of the pixels); cost at 1080p is in RENDER-COST.md.
- Sprites, panels and UI are drawn after it and stay sharp.
- Probe captures draw without it.
- Very wide blur (`max_blur` far above 24) gets grainy: 48 samples spread over a larger
  disc. A quality setting can be added later without changing the resource's fields.
