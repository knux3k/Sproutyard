# 0439: Fluid surfaces as built: corner meshes per chunk, eased in the shader

Date: 2026-12-09. Status: accepted. Package WLD-10 (design: decision 0719; core: 0477; two
scales: 0481).

## Context

Decision 0719 asked for drawing of fluid fields: a mesh per chunk from the column tops,
coarser with distance, fine tiles drawn instead of the coarse cells beneath without a gap,
colour from the top type tinted by what is dissolved, a flow attribute for moving normals,
heights eased between ticks, and upload only for chunks that changed. The fields step in the
simulation and must not change because something draws them.

## Decision

- **Opt in.** `FluidSurface { roughness, waves, fade_m, min_depth_mm, chunks_per_tick }` on
  the field's entity (defaults 0.06, 0.35, 0.8 m, 2 mm, 32). Without it nothing is built and
  the draw hook adds nothing. The component is scene data; the meshes are not (they live in
  `GameMeshes` and the field's working state), so drawing never changes the state hash.
- **No new renderer code.** The module builds `GameMesh`es and draws them through
  `BulkDrawHooks` with a game shader stored as `engine/fluid_surface` (`// @blend alpha`,
  `// @double_sided`, `// @no_shadows`), as terrain does. The renderer, its passes and
  every scene without a `FluidSurface` draw as before.
- **Vertices on cell corners.** A corner's height, colour and flow are the means of the wet
  cells around it that are not under a tile; a corner with none takes its wet neighbours'
  height, fully clear, so the surface fades out at the shore. Only wet cells (at least
  `min_depth_mm`) get triangles. Two chunks at one level share their edge exactly, so chunks
  have no skirts: a see-through wall between them showed as a dark line.
- **Levels.** Three per coarse chunk (a vertex every 1, 2 and 4 cells), picked per frame by
  distance as terrain picks its levels (level `l` from `2^(l+1)` chunk sides away).
- **Tiles.** One mesh per open tile at fine detail over the tile's own cells. Toward coarse
  cells it has a skirt half a coarse cell deep, clear at the bottom; toward another open tile
  none (two tiles meet at one height).
- **Colour.** The top layer (lightest type present) gives the colour; each dissolved type
  mixes in its colour by its share times 8 (capped at 1) times its alpha. Alpha follows
  Beer-Lambert: `1 - (1 - a) ^ (depth / fade_m)`, so a type's alpha is what `fade_m` of it
  shows, a thin film is nearly clear and deep fluid nearly opaque.
- **Flow and ripples.** The UV holds the top layer's net flow in m/s; the surface stage
  adds three ripple sets advected by it, stronger where it runs fast (`waves` scales them).
- **Easing.** The normal's Y carries how far the vertex moved since the mesh before (X and Z
  carry the slope). The vertex stage adds it back by one minus the frame's place between
  ticks (the bulk copy value), so a surface glides between steps. A mesh built with easing is
  built once more the next tick, with nothing to ease.
- **What is rebuilt.** A coarse chunk when its cells changed (`Grid::redraw`, set where
  `dirty` is, cleared by drawing so saves and drawing do not clear each other's marks), at
  most `chunks_per_tick` a tick in queue order, built on the job pool; a tile when it
  changed. Tile and chunk meshes go into `GameMeshes` in one go after the build.

## Measured

- Example `fluid-surfaces` (32 x 64 m at 0.5 m, a lake spilling down a channel, an oil film
  on water in a hollow inside fine tiles, over a terrain): reference images
  `examples/reference/fluid-surfaces-wide.png` and `fluid-surfaces-oil.png` at tick 900.
- Upload over 3,000 ticks of that example: peak 666 KB, mean 596 KB a tick (48 bytes a
  vertex), under the 1 MB a tick of decision 0719.
- CPU: a dam break through a 256 x 256 field of 2 m cells stepped every 4 ticks costs
  0.54 ms more a tick with a surface than without (release, 4 cores; budget 1.0 ms,
  `engine_budgets fluid_surface_budgets`). Serially it was 1.1 ms.
- GPU per megapixel: not measured. The cloud machine draws on a CPU rasterizer
  (llvmpipe: about 1.5 s for a 640 x 360 frame of the whole scene), which says nothing about
  a GPU; the first desktop pass (OWN-1) records it.

## Consequences

- WLD-5 water shading can replace the game shader on these meshes later; the vertex layout
  (slope and easing in the normal, flow in the UV) is the contract.
- The surface does not show depth by refraction or shore foam yet, and an LOD seam between
  chunks at different levels can open a crack a few centimetres wide (no skirts).
