# 0395: See-through surfaces read copies of the scene

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity).
Roadmap package REN-9.

## Context

Blended materials draw after the opaque phase, farthest first, with plain alpha (decision
0280). Glass cannot bend or blur what is behind it, water cannot fade where it meets the
shore, and soft particles (REN-13) and water (WLD-5) need the scene's colour and depth.
The world of a view is one render pass whose colour is usually multisampled and resolved
into a target the renderer does not own (a window surface, an internal image of render
scale), so that target can be neither copied from nor sampled.

## Options

1. Last frame's picture: no split of the pass, but it lags behind motion and a reference
   image needs two frames.
2. Split the world pass after the opaque phase and copy colour and depth out of the
   targets: needs copy and sampling rights on every target, and a multisampled depth cannot
   be copied.
3. Split the world pass after the opaque phase, but let the copies land in images the pass
   owns: the multisampled colour resolves into the copy at the split (and is kept for the
   second half); a single-sampled world draws its opaque half into the copy, which the second
   half starts by drawing back. Depth comes from a depth-only pass of the opaque models at
   full size, one sample, before the world pass (as ambient occlusion does at half size).

## Decision

Option 3.

- Component `SeeThrough { refraction, thickness, blur, tint, fade, crossing }` beside a
  see-through (blended) model. `refraction` is the index of refraction (1: straight),
  `thickness` the metres behind the surface where the bent ray is measured, `blur` 0 to 1
  rough transmission, `tint` the colour of light passing through, `fade` the metres over
  which the surface fades in from where it meets geometry (0: none), `crossing` puts it in
  the order-independent blend (decision 0396). A model without it draws as before.
- Its draws take the new `READS_SCENE` pipeline variant: the standard lit surface, then, in
  `shaders/see_through.wgsl`, what is behind it from the colour copy at the bent position
  (straight where the bent position lands on something in front of the surface), blurred by
  a disc of taps for `blur`, times `tint`, under the surface by its alpha. The surface writes
  the result with no blending: the copy already holds what is behind it.
- The slot of each `SeeThrough` entity rides in the fourth number of the instance's emissive
  (unused until now); the settings are a storage array in group 3 with the copies.
- Fog: the copy is fogged at the distance of what is behind; the surface's own light is
  fogged at its own distance, so nothing is fogged twice.
- Where it does not apply: skinned models and game shaders keep plain alpha. Cut-outs and
  crowds are not in the depth copy (the depth pass draws opaque static and skinned parts).
  A see-through surface behind another one that reads the scene does not show through it
  (the copy holds only the opaque phase); crossing surfaces use decision 0396 instead.
- Images: per world image size and target format (final or floating-point), shared by the
  views of that size, dropped with the last frame that used them. A reflection probe
  capture draws every see-through surface with plain alpha.
- Under multisampling the surface reads the resolved copy, so at its edges it differs a
  little from plain alpha, which blends each sample over its own.
- Both eyes: a frame that reads the scene draws the eyes in two passes, not single-pass
  stereo. `RenderScale` works: the copies have the world image's size.
- Off costs nothing: without a `SeeThrough` the pass is not split, no image is made and no
  depth pass runs.

## Focuses

Graphics: glass, water and soft edges. Performance: the cost is one depth-only pass, one
resolve or draw-back and the images, only on frames that use it. Modularity: one new file
per pass (`renderer/see_through.rs`, `shaders/see_through.wgsl`), one line in the pass list.
