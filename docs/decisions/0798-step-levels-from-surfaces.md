# 0798: Levels of detail of STEP models from their surfaces

Status: accepted (AST-22).

## Problem

A STEP model's reduced levels came from the renderer's simplifier (meshoptimizer on the
finest mesh, decision 0080), which knows nothing of the true surfaces: it halves the
triangles whatever they cost in shape, and a merged mesh (material map, `#stage.material`)
keeps every small part at every level.

## Decision

- `engine_step::Settings::levels` meshes each solid again per level. A level's chord is the
  larger of `chord_mm` and `chord_share` of the solid's box diagonal, because the renderer
  picks a part's level by the part's own size on screen; a fixed chord broke a small torus
  into a shape larger than itself. STEP models get two: 1/150 of the size and 1.5 times the
  curve angle, then 1/40 and 3 times (capped at 1.2 rad). A level the mesher refuses, or that
  has more triangles than the finest, repeats the level before, so every level is closed.
- `MeshData::levels` carries them (own vertices, normals, grain coordinates, wear colours).
  The renderer appends their vertices after the finest mesh's in one buffer and uses their
  index lists instead of the simplifier's. Positions stay the finest mesh's only, so bounds,
  colliders and hashes do not move.
- Merging (`piece::merge`) keeps levels when every part has them, leaving out of level 1 the
  parts under 1 % of the merged size and of level 2 those under 4 % (about a pixel where each
  level starts).
- Import setting `levels`: `surface` (default) or `simplify` (the levels every other model
  gets). The STEP blob stores levels (version 4).
- Measured on two fixtures (proof line of AST-22): the surface levels keep two to five times
  less error per triangle at level 2 and about the same at level 1, and no open edges either
  way; so `surface` is the default.

## Rejected

- One chord per level for the whole file: right for the whole model's size on screen, wrong
  for the parts, which are what the renderer switches.
- Threads for the level meshing: the reader is single-threaded and its triangle budget is
  counted in order; left for a later package.
