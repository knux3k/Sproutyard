# Roads, walls, rails and routes: paths

A curve is one entity with a `Path` (decision 0426), not many straight boxes. On in the
default build (feature `path`).

- `Path { points, closed, kind }`, points in the entity's own space. `kind`: "Straight"
  (sharp corners), "Smooth" (a curve through every point), "Handles" (point, out handle,
  next point's in handle, next point...; open paths have 3 per segment plus 1, closed 3 per
  segment). A quarter circle of radius r: handles 0.5523 r along the tangents.
- Read it with `path_sample` (length, up to 64 points and directions, or `count` even
  steps) and, in scripts, `engine.pathAt(path, distance)` (world `x`, `y`, `z`, `tangent`,
  `length`; a closed path wraps, an open one holds at its ends).
- `mesh_sweep` sweeps a 2D `outline` along it (decision 0427): x to the right, y up,
  looking along the path. Each edge faces its left: a road outline goes left to right
  (`[[-3, 0], [3, 0]]`), a wall goes up, across and down (`[[-0.25, 0], [-0.25, 1],
  [0.25, 1], [0.25, 0]]`), a `closed` outline is listed clockwise. Rings every `step` m on
  curves and at every path point (mitred corners keep a wall's thickness); `banks` in
  degrees per path point (+ tips the right side down); `caps` close the ends of an open
  path; `smooth` shares normals (tubes); u along the outline, v along the path, per
  `uv_length` m. It adds a `PathSweep` and `Model { asset: "mesh:<mesh>" }`, rebuilt when
  the path changes; `collider: true` adds a triangle mesh collider of the same mesh; `glb`
  writes the mesh to a file beside the scene instead (for other tools).
- `OnPath { path, distance, speed, mode, face }` moves an entity each tick before physics:
  "Once" (stops, logs a "path_end" event), "Loop", "BackAndForth" (`speed` flips). A kinematic
  body on a path carries what stands on it. `face` turns it along the path.
