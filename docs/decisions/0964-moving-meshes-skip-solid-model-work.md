# 0964: Meshes stored anew skip the work only solid models need

Date: 2026-12-27. Status: accepted. On decisions 0180 (game meshes), 0418 (occlusion culling)
and 0439 (fluid surfaces).

## Problem

A water surface that moves is stored anew chunk by chunk, up to 32 chunks and every open tile
a tick. For each upload the renderer also made:

- a shape to hide other models behind (0418), up to 512 triangles merged into flat polygons,
  even with occlusion culling off. Water is only drawn in bulk, and bulk draws never hide
  anything;
- under `LevelOfDetail`, two simplified copies, though coarse chunks have levels of their own.

A 1 km windy sea with 16 fine tiles took 58 ms a frame to record, against 0.7 ms at rest.

## Decision

- A game mesh gets the shape only when an entity draws it and the scene has
  `OcclusionCulling`. One uploaded before that gets it the first frame it is asked for,
  without a new upload. What is hidden, and so the picture, stays the same.
- `GameMesh::fixed_detail`: the renderer never simplifies such a mesh. Fluid surfaces set it.
  Other game meshes and glTF models are simplified as before.

Refused: simplifying on worker threads or only after a mesh has been still for some frames.
The picture would then depend on timing.

## Results

Windy sea of 256 x 256 cells of 4 m, 16 tiles of 32 cells, both eyes in one pass at 64 x 64
pixels, software GPU, median milliseconds of recording a frame:

| Scene | Before | After |
|---|---|---|
| wind, `LevelOfDetail` on | 57.7 | 1.4 |
| wind, `LevelOfDetail` off | 33.3 | 1.5 |
| wind, `chunks_per_tick` 1 | 17.8 | 1.0 |
| wind, `FluidSurfaceHold` 2 mm | 0.8 | 0.6 |
| no wind, at rest | 0.7 | 0.5 |

Pictures of four examples (two of fluid on ground, a windy sea, a meadow of glTF plants) at
three distances under `LevelOfDetail`, before and after: the meadow is the same to the byte. In
the water at most 0.4 % of the pixels differ, by at most 10 of 255, along edges and shores,
apart from one pixel in each of two sea pictures (100 of 255).

A chunk that was not stored anew costs one draw, about 17 microseconds on that machine.

## Limits

Fine tiles far from the eye are now drawn whole under `LevelOfDetail`: tiles open round a
focus, so few are. Neighbouring pieces can no longer be simplified differently along their
shared edge. A flat wall whose outline has more than 16 corners after merging still hides less than it
could (the occlusion map fills only the first 16): seen here, not changed. State hashes do not change: this is drawing only. A game that builds a
`GameMesh` with every field written out adds the new one.

## Tests

`renderer::game_mesh::tests` (drawn): a wall drawn by an entity keeps its copies, gets its shape
once occlusion culling is on and hides what is behind it with the same picture; a mesh drawn in
bulk gets neither.
