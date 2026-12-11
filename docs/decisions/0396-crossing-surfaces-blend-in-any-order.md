# 0396: Crossing see-through surfaces blend in any order

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 3 (performance).
Roadmap package REN-9.

## Context

See-through models are sorted by the distance of their centres (decision 0280). Two panes
that cross, leaves of a bush or smoke cards cannot be sorted that way: half of each lies in
front of the other, so one half always draws in the wrong order. The package asks for an
optional order-independent blend.

## Options

1. Split crossing meshes on the CPU and sort the pieces: exact for a few panes, costly for
   many and for moving ones.
2. Depth peeling: exact, but one full pass of the see-through models per layer.
3. Per-pixel lists of fragments, sorted in a resolve pass: exact, but needs storage writes
   and atomics in the fragment stage and a memory bound per pixel.
4. Weighted blended order-independent transparency (McGuire and Bavoil 2013): one pass into
   two images (a weighted sum of colour and coverage, and the product of what each surface
   lets through), then one full-screen composite. Not exact: it is an average weighted by
   nearness, so a stack of strong colours reads less layered than sorting would.

## Decision

Option 4, opt-in per model with `SeeThrough.crossing`.

- The crossing pass runs between the opaque half and the second half of a split world pass
  (decision 0395), into two single-sampled images of the world image's size: `Rgba16Float`
  for the weighted colour, `R8Unorm` for what is let through. It tests against the depth
  copy, bound read-only (so `fade` reads it too), and writes no depth.
- Weight: the distance weight of the paper's equation 10, capped at 300 so floating-point
  light times the weight stays inside half floats.
- The composite is one full-screen triangle drawn first in the second half, alpha-blended
  over the scene; sorted see-through models then draw over it.
- Crossing surfaces do not bend, blur or tint what is behind (they read no colour copy);
  `fade` still applies. Each surface is lit and fogged as any see-through surface is.
- The images are single-sampled: crossing edges are not multisampled.

## Focuses

Graphics: crossing panes look right from every side. Performance: one pass of only the
crossing models and one full-screen composite, on frames that have such models.
