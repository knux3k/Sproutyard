# 0384: Cut-out edges from alpha to coverage, highlights calmed by a roughness clamp

Date: 2026-12-06. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity),
2 (context). Roadmap package REN-2.

## Context

Multisampling smooths the edges of triangles, but a cut-out material (alpha mode `MASK`)
makes its edge in the fragment shader by discarding, which multisampling cannot see:
leaves, fences and hair stayed as jagged as at 1x. Small or curved shiny surfaces sparkle:
their GGX highlight is narrower than a pixel, so it lands on a pixel or misses it as the
camera moves.

## Options

1. Cut-outs: alpha to coverage with the alpha sharpened to one pixel around the cutoff
   (alpha divided by its screen-space width), or alpha blending of cut-outs (needs sorting,
   breaks depth), or more samples (cost, and still a hard per-sample cut).
2. Highlights: raise roughness by the normal's variance across the pixel footprint
   (Kaplanyan and Hoffman 2016, as Filament ships it), or Toksvig from normal map mips
   (normal maps only, not curved geometry), or temporal anti-aliasing (needs motion vectors).

## Decision

Alpha to coverage and the variance clamp, both in one resource `AntiAliasing` with the post
pass of decision 0383: `{ post, cutouts, specular }`, neutral when all are off.

- Coverage is a pipeline variant (bit 4 of the lit variants of decision 0280), so frames
  without it use the old pipelines. Its fragment entry `fs_coverage` shares the lit shader
  with `fs_main` (one function, a constant argument): the alpha becomes
  `(a - cutoff) / fwidth(a) + 0.5`, clamped, and nothing is discarded. Only parts with a
  cut-out material, not blended, on a multisampled renderer (alpha to coverage needs more
  than one sample); the shadow and prepass paths keep the hard cut. Static, skinned and
  stereo pipelines get it; opaque game shaders get a lazily made coverage pipeline for the
  final and HDR targets. Warm-up makes the coverage variants of the loaded cut-out parts
  once a frame asks.
- The screen-space changes (alpha width, normal change) are taken right after the textures
  are read and before a game's `surface` function, which may discard; they use the texture
  alpha and the normal-mapped normal.
- Specular: a flag in the lights uniform (no new binding); `specular` scales the variance
  (0.25 at 1, Kaplanyan's value) and the kernel is capped at 0.18 in alpha squared, so flat
  areas keep their look. One uniform branch per pixel when off.

## Consequences

- No existing reference image or hash changes; the neutral resource draws the same pixels.
- Measured (`tests/edges.rs`, software GPU): hard edge steps of a cut-out fence under 4x fall
  2.1 times with `cutouts`; the frame-to-frame flicker of small chrome balls, relative to
  their light, falls 7.8 times with `specular` 1.
- The clamp spreads a highlight's light over the surface, so tiny smooth metal looks brighter
  and rougher from far away, which is closer to the average of the real thing.
- Coverage edges are as soft as the sample count allows (5 levels at 4x); at 1x the option
  is idle and the post pass does the work.
- Focuses: graphics (foliage and metal without sparkle), performance (variants and a flag,
  nothing when off), modularity (game shaders included), context (one resource).
