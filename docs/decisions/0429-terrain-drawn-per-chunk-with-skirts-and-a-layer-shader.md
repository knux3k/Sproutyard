# 0429: Terrain is drawn per chunk at four detail levels with skirts, and one layer shader

Date: 2026-12-07. Status: accepted. Package WLD-3.

## Context

A 1 km terrain at 1 m cells is two million triangles at full detail: too many for a headset
frame. The renderer already culls and shadows bulk draws per copy and draws game meshes
(decision 0180) with game shaders (decision 0181) that bind four images.

## Decision

- **Chunks of 64 x 64 cells.** Each chunk is four game meshes, one per detail level (every
  1, 2, 4 and 8 cells), positions relative to the chunk's corner so `f32` keeps millimetres
  far from the origin. A bulk draw hook (`BulkDrawHooks`) gives one copy per chunk and picks
  the level from the horizontal distance between the eye and the chunk's centre: level `l`
  from `2^(l+1)` chunk sides. The renderer culls each chunk against every view and shadow
  cascade like any copy. The renderer's own `LevelOfDetail` simplifier is not used: it would
  cut chunk edges differently on each side.
- **Skirts, not stitching.** Each level carries a ring of vertical triangles hanging from
  its edge by the chunk's height range plus one cell. A coarser neighbour's edge can be lower
  than this one's by at most that, so no crack shows, and no chunk depends on its
  neighbours' levels (a level change rebuilds nothing).
- **Same triangles as the collider.** Every cell is split on the diagonal from its low
  corner to its high corner, as the physics height field splits it, and the ground seam
  interpolates on the same triangles, so what is drawn, what collides and what is read agree.
- **One built-in game shader** (`engine/terrain`, stored in `GameShaders` by the module):
  layer weights are the vertex colour; each layer's texture (`tex0` to `tex3`) is tiled by
  world X and Z every `tiling_m` metres and multiplied by its colour (passed as a 24-bit
  integer in one shader number, exact in `f32`); roughness blends the same way. It goes
  through the engine's lights, shadows, fog and tone mapping.
- **Layer normal maps are not drawn yet.** A game shader binds four images and the four
  layer colours use them. The package asked for base colour, normal and roughness per
  layer; roughness is a number per layer and normal maps wait for game shaders that bind
  more images (open question under WLD-3).
- **Meshes rebuild per touched chunk**, on the job pool (pure functions of the grid), and
  only when an edit or a scene change touched them.

## Consequences

- Graphics: smooth normals from neighbouring heights at each level, shadows and fog as on
  any model; reference image `examples/reference/terrain-valley.png`.
- Performance: a far chunk is 162 triangles instead of 8,192; drawing costs one copy per
  chunk. Measured cost is in the WLD-3 proof line.
- Modularity: no renderer change; the renderer does not learn what a terrain is.
