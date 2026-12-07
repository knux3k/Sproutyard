# 0430: The ground seam is a core table of functions in whole millimetres

Date: 2026-12-07. Status: accepted. Package WLD-3 (with decisions 0333 and 0719).

## Context

Fluids (PHY-10) and navigation (NAV-6) need the ground: heights to flow over, versions to
know when to rebake, the game's numbers per layer (soaking). The plan (decision 0333) says
modules never depend on each other's crates and meet through hook resources in core, the
pattern of `TileAccess`. Whichever of WLD-3 and PHY-10 landed first adds the hook.

## Decision

- **`engine_core::ground::GroundAccess`**, a resource of plain function pointers that the
  ground module inserts in `init` (not simulation state; not in the scene, schema or hash):
  - `heights(world, read, out)`: a rectangle of samples at the reader's cell size, sample
    `(i, j)` at the centre of its cell, row after row along +Z, into the reader's slice, in
    whole millimetres; `NO_GROUND` off the ground. Heights between vertices are integer
    interpolation on the drawn triangles, floor division, so every machine reads the same.
  - `weights(world, read, out)`: four layer weights per sample (summing to 255), zero off
    the ground.
  - `version(world, x_mm, z_mm)`: the version of the 64-cell chunk holding a point, an
    FNV-1a of its heights and weights, so equal versions mean equal ground across saves,
    restores and machines.
  - `changed(world, out)`: the rectangles edited since the end of the last tick (cleared in
    the `End` stage).
  - `numbers(world, x_mm, z_mm, layer, out)`: the game's numbers for a layer, never read by
    the engine.
  - `height_at(world, x, z)` and `edit(world, stroke)` for game code and scripts. Other
    simulation modules read the ground and never write it (decision 0719).
- **World millimetres everywhere.** A terrain's corner is rounded to whole millimetres once;
  a terrain is axis aligned, so a read needs no rotation.
- **Several terrains:** the first by scene id that covers a point answers for it.
- Scripts reach it as `engine.groundHeight(x, z)` and `engine.groundEdit({...})`, without
  depending on the terrain crate, as `engine.tile` does for tile maps.

## Consequences

- Modularity: fluids and navigation compile and run without terrain; with no ground module
  the resource is absent and readers fall back to their own ground.
- Tokens: one small resource with seven functions; nothing new in scenes.
- Performance: a read is one pass over the caller's samples, no allocation.
- Streamed tiles (WLD-9) fill the same functions; tile load and unload events are added
  there.
