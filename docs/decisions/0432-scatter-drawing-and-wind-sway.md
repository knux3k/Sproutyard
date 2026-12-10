# 0432: Scatter draws in cells that thin with distance; grass sways in the vertex stage

Date: 2026-12-10. Status: accepted. Package WLD-4.

## Context

A scatter of 100,000 copies must hold a frame budget, and grass should move with the one
`Wind` resource (PHY-7, decision 0479) that physics and fluids already read, without the
simulation paying for it. With no wind the picture must be the one a still scene draws.

## Decision

- **Bulk draws per cell and item**, filled by a `BulkDrawHooks` function from the built cells
  (decision 0431). The renderer culls each copy against every view and picks a model's own
  reduced meshes under `LevelOfDetail`, as for every bulk copy. The hook adds what only the
  scatter knows. With one perspective camera, a cell wholly outside a cone round its forward
  is skipped before the renderer sees its copies: half the camera's diagonal field of view at
  a 21:9 image plus 5 degrees, never under 70 degrees (a headset draws each eye wider than the
  scene camera says), the cell grown by its tallest copy and 4 m for shadows. With several
  cameras or none, no cone. A cell farther than `far_m` from the eye is skipped, and from `thin_m` on a
  cell draws a falling share of its copies (all at `thin_m`, none at `far_m`). Copies in a cell
  are sorted by a random rank, so the share is a prefix: copies fade out in a stable order and
  the frame copies one slice per run.
- **The built-in grass tuft** `mesh:scatter/grass`: seven tapered blades, both faces as
  triangles (no `@double_sided`, so the standard shader draws it the same), vertex colours
  from a dark base to a light tip, 0.5 m tall, with two reduced levels (four and two blades).
- **Sway in the vertex stage.** An item with `sway` above 0 is drawn with the built-in game
  shader `engine/scatter-sway` while the scene has a `Wind` with `strength` above 0. Each copy's
  value is its base point and height; the shader bends a vertex along the wind by the square of
  its height share, by `sway` times the wind speed over 10 m/s (at most 0.9 of the height), with
  the gust factor of `Wind::at` at the copy's base and a small flutter, and lowers the tip so
  the blade keeps its length. The vertex function runs in shadow passes, so shadows sway too.
- **Wind off is the old image.** Without `Wind`, or at strength 0, no shader is given and the
  copies are drawn by the standard shader exactly as a still scatter: same draw list, same
  pixels. Sway is presentation: it never enters the state hash and no system reads it.

## Consequences

- Modularity: the renderer learns nothing about grass; the shader is a game shader the module
  stores.
- Tokens: nothing to write for wind beyond the existing `Wind` resource and one `sway` number.
- Performance: per frame, one cone and one distance test per cell and one copy of each drawn
  slice; the sway costs a few sines per vertex. The renderer's per-copy culling is most of the
  render CPU, so the cone cut it from 12.8 to 10.1 ms for 106,000 copies on a 4-core cloud
  machine (budget `scatter_budgets`; the example as written 7.9 ms).
- Graphics: wind moves grass in time with gusts that sweep across the ground, the same gusts
  that push bodies.
- Copies have no per-copy fade: a thinned copy pops out. A dither fade would need a shader on
  every item. Not done.
