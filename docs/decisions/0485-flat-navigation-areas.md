# 0485: Flat navigation areas share the round-world grid, search and steering

Date: 2026-12-02. Status: accepted. Package NAV-1.

## Context

Path finding existed only for round worlds (`NavSurface`, decisions 0231 and 0232). Most games
are flat: a 3D room or level, or a 2D top-down map. The porting table listed `NavMeshAgent` as
a gap. Search (`astar`, `shared`, `smooth`) and steering were written against `Grid`'s
functions (`can_step`, `step_cost`, `estimate`, `line_open`, `cells_within`, `ground`), so a
second grid shape behind those functions gives flat worlds everything round worlds have.

## Decision

- **`Grid` holds a plain enum `Shape`** (`Sphere` or `Flat`), matched inside the grid's own
  functions. No trait object and no generic: search and steering are unchanged, and the sphere
  arm of every function is the code that was there before, so round-world routes and hashes
  stay bit for bit.
- **A flat grid is a rectangle of square cells in the area's local XZ plane**, local +Y up,
  origin at the rectangle's centre. Cell centres are stored in metres (the sphere stores unit
  directions), and `radius` is 1, so edge lengths, estimates and line-of-sight steps use the
  same formulas. Its estimate is the octile distance in the same rounded millimetres as its
  edges (an exact lower bound on an 8-way grid), so A* expands fewer cells than with the
  straight-line estimate.
- **Height steps are an edge rule**: on a flat grid a step between neighbours whose ground
  differs by more than `step_height` is not allowed (`can_step`, line of sight). The sphere
  has no such rule and keeps its code path.
- **New component `NavArea { size, cell, max_grade, step_height, clearance }`**. `NavAgent`,
  `NavObstacle`, `rebake`, `bake_with`, `find_path`, `nav_path` and `nav_agents` take an
  entity with either a `NavSurface` or a `NavArea`. One height per cell: no bridges over
  walkable ground (NAV-2 adds levels).
- **2D**: when physics runs in 2D (`PhysicsMode::Dim2`) the area lies in the world XY plane.
  The area's frame is its `Transform` turned -90° about X, so local XZ maps to world XY and
  the grid code is the same. 2D agents keep their own z and rotation.

## Alternatives

- A `trait NavGrid` with two implementations: a vtable call per neighbour step in the search's
  inner loop, and generic search code; the roadmap asks for a plain enum.
- A navigation mesh for flat worlds (Recast style): faster long searches, but a second search
  and steering stack, float-heavy building that is hard to keep bit-exact, and slow rebuilds.
- A separate flat crate: duplicates search, steering, queueing and snapshots.

## Consequences

- One code path for round and flat worlds; a fix to search or steering helps both.
- Flat grids cost 4 bytes of centre per axis per cell like sphere grids; a 256 × 256 area is
  65,536 cells (about 3 MB with neighbour tables).
- Overhangs count as ground (one height per cell): a table top blocks the floor under it.
