# 0449: Script rays, sweeps and overlaps see solid tiles

Date: 2026-12-11. Status: accepted. Package TWO-4.

## Context

Solid tile cells are fixed game bodies (decision 0440). Queries leave game bodies out
because they belong to Rust modules, so a script ray went through a wall of tiles (the gap
TWO-1 recorded, decision 0332).

## Decision

- Core gains `TILE_KEY_BIT`, `TileCell { layer, x, y }`, `RayHit.tile`, the `TileResolve`
  hook and `RayFirstQuery`. The tile map module inserts `TileResolve`; the physics crate
  never depends on it.
- The script query options set `QueryOptions.tiles`, which keeps the bodies whose key has
  the tile bit when bodies are otherwise skipped. Rust queries (`raycast`, IK, audio
  occlusion, the agent's shape queries) are unchanged.
- A hit on a tile is reported with `entity` the tile map's entity and `tile` `{layer, x, y}`
  (row 0 at the top). The cell is found by moving the hit point a quarter cell into the box
  against the surface normal and reading the point in the map's own frame; a body is a merged
  rectangle, so the cell cannot come from the body itself.
- `engine.raycast` uses `RayFirstQuery` when physics is loaded, so it sees what `raycastAll`
  and `shapeCast` see; without physics it keeps the old `RayCaster`.
- `engine.overlap` lists a map once when a solid tile of it is under the shape. It names the
  map, not the cells: the cells under a shape are a different (and larger) answer than a hit.

## Focuses

- Modularity: one resource type each way, no new crate dependency.
- Performance: scripts' first-hit ray now goes through the shared query code; a scene with no
  tile maps has no tile bodies, so nothing is added to its rays.

## Alternatives

- Let every query see tile bodies: changes IK, audio and navigation in tile worlds without
  anyone asking.
- Put the map and cell in the body key: a box covers many cells.

## Consequences

- `examples/tile-ray.test.json` pins a ray, a sweep, `raycastAll` and an overlap across a wall.
