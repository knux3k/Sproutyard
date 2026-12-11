# 0427: Meshes are swept along paths from a recipe component, or written to a .glb

Date: 2026-12-10. Status: accepted. Package WLD-2.

## Context

A road, a wall, a rail or a pipe is a 2D cross-section carried along a curve (decision 0426).
The package asked for an operation `mesh_sweep` that makes a game mesh or a `.glb` beside the
scene, with caps, banking, texture coordinates by length and an optional `TriMesh` collider.
Game meshes made in code are not saved (decision 0180): something must make the mesh again
when the scene loads.

## Decision

- **A recipe component, `PathSweep`, beside the `Path`**: `mesh` (the game mesh name),
  `outline` (2 to 256 points, x to the right and y up looking along the path), `u` (texture u
  per outline point, or empty for length along the outline), `closed`, `smooth`, `caps`,
  `banks` (degrees per path point), `step` and `uv_length`. The module builds the mesh when
  the scene loads and again when the path or the recipe changes, and stores it in
  `GameMeshes`; `Model { asset: "mesh:<mesh>" }` draws it and a `TriMesh` collider of the
  same name collides with it (physics already rebuilds a shape when its mesh is stored
  again). The mesh is a pure function of scene data.
- **`mesh_sweep` writes that recipe** (and the `Model`, and with `collider` the collider)
  through the same edit path as other operations, for a file or a live session, and reports
  rings, vertices, triangles, length and bounds from the module's own builder. With `glb` it
  writes the mesh beside the scene instead (positions, normals, uvs, 32-bit indices, no
  material) and the `Model` and collider name the file; the recipe is removed, since the file
  does not follow later path edits.
- **Rings** go every `step` (default 1) along curves and at every path point, so a straight
  path gets one ring per corner. Each ring's frame: forward along the path, up as close to
  the path's +Y as forward allows (the last ring's up when forward is vertical), right =
  forward x up, then rolled by the bank angle (`libm` sin and cos, + turns the right side
  down), interpolated by distance between path points. Corners of straight paths take the
  mean direction and widen the outline sideways by 1 / cos of half the turn (at most 4) so
  walls keep their thickness.
- **Facing rule**: each outline edge faces its left, walking from one point to the next, as
  seen looking along the path. A road outline goes left to right and faces up; a closed
  outline listed clockwise faces out. One rule for open and closed outlines; a unit test
  checks every triangle against its normals.
- `smooth` shares a vertex and averaged normal per outline point (tubes); otherwise each edge
  has its own vertices and flat normal. `caps` close both ends of an open path when the
  outline is closed (ear clipping, so concave outlines work). At most 1,048,576 vertices per
  sweep, refused with `path.sweep` beyond.

## Consequences

- Modularity: the renderer and physics learn nothing new: they see a game mesh.
- Tokens: an agent writes four outline points and reads back counts and bounds; the scene
  holds the recipe, never the vertices.
- Performance: a 6 m road along a 2.1 km path (2,299 rings) builds in 0.6 ms (release);
  meshes are rebuilt only when their input changes. The two operations add 3.9 KB to the full
  tool listing and 2.6 KB to the lean one: they are pinned in their own
  group files, `tests/budgets/tools/mesh.txt` and `path.txt` (decision 0725).
- Graphics: one material per sweep (no vertex colours from the recipe); texture coordinates
  run along the path, so a tiling texture follows curves.
- Proof: `examples/path-track.scene.json`, the proof game's oval with its 52 wall boxes
  replaced by two swept walls with `TriMesh` colliders, drives three laps and wins
  (`path-track.test.json`), and its idle run matches a reference image.
