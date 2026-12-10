# 0386: Ambient occlusion on screen: scalable taps on a half-size depth pass

Date: 2026-12-10. Status: accepted. Focuses 4 (graphics), 3 (performance), 2 (context).
Roadmap package REN-4.

## Context

Ambient, sky and environment light reach every point of a surface the same way, so corners,
creases and the ground under props look flat and objects seem to float. A material's own
occlusion texture (decisions 0385, 0401) helps only where an artist baked one, and only
within one model. The renderer is forward: there is no stored depth or normal buffer, and the
view's depth is multisampled (4x by default) and discarded after the main pass.

## Options

1. Screen-space occlusion from depth (Crytek style): random points in a sphere, compared
   with the depth buffer. Simple, but dark halos where a near object meets a far background
   unless every sample has a range check, and grey self-occlusion on flat ground.
2. Scalable ambient obscurance (McGuire and others): taps spiralled over the projected
   radius in screen space, each counted by the cosine between the surface normal and the
   direction to what the tap hit, with a falloff to nothing at the radius. The falloff in
   three dimensions is also the range check, so far backgrounds are never darkened.
3. Horizon-based (HBAO, GTAO): better contact detail, but a horizon search per direction
   (more taps, more code) and, for GTAO, a temporal filter that needs motion vectors the
   renderer does not have.

## Decision

Option 2, at half resolution, as its own pass file (decision 0405) that runs before each
view's world pass:

- Depth: a depth-only pass of the opaque models at half size, single-sampled, with the
  shadow maps' vertex entry points and no bias. Cheaper than resolving a multisampled depth,
  the same at every sample count, and it leaves the multisampled passes untouched. Cut-outs
  and see-through parts are not in it (as with the ray-traced prepass, decision 0093).
- Occlusion: normals from the depth (the neighbour on each axis that continues the surface
  best, so edges keep their own surface), taps on a 7-turn spiral turned per pixel by
  interleaved gradient noise. `quality` picks 6, 12 or 24 taps and a blur of 2, 3 or 5 taps
  each side.
- Blur: two passes, across then down, Gaussian taps that count only where the depth key is
  close to the centre's, so occlusion of a near object never bleeds onto what is behind.
- Apply: the lit shader reads the result through binding 13 of the lights group and
  multiplies it into the material's occlusion: ambient, sky and environment light only;
  sun, lamps, emissive and reflections of probes are left alone. It upsamples with the four
  texels around the pixel, each weighted by how well its depth key matches the pixel's, so
  edges stay sharp; a pixel no texel matches (glass, a crowd) is left open.
- Off costs nothing: no images, no passes, one uniform flag the lit shader branches on the
  same way for every pixel of a frame (as decision 0401). A neutral `intensity` 0 is off.

## Consequences

- Corners and contact shadows without baking, in every scene that adds one resource.
- The extra geometry pass draws every opaque model once more at a quarter of the pixels.
  Costs per quality level are in RENDER-COST.md.
- Instanced crowds and moving game-shader vertices are not in the
  depth pass, so they neither cast nor receive occlusion; noted in the package's record.
- Focuses: graphics (grounded objects, readable shapes), performance (half size, cost only
  when on, quality levels for headsets), context (one resource of three fields).
