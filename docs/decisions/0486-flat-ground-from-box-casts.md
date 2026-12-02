# 0486: Flat areas find ground with box casts after the first physics step

Date: 2026-12-02. Status: accepted. Package NAV-1.

## Context

A `NavArea` (decision 0485) needs each cell's ground height and whether it is walkable, from
the scene's colliders. The navigation crate must not depend on physics (it already reads the
ground of round worlds through the `RayCaster` resource). Rapier's queries read its broad
phase, which is filled by the first physics step: a query made while a scene loads sees no
collider at all.

## Decision

- **Probes go through core's shape queries** (`ShapeCastQuery`, `OverlapQuery`, which the
  physics module offers for scripts; scene colliders only, game bodies left out), plus a small
  core resource `PhysicsPlane { two_d }` that physics sets while the scene has physics. They
  use Rapier's `cast_shape` and `intersect_shape` under `enhanced-determinism`; results come
  back in cell order from `Jobs::map_chunks_heavy`, so a bake is the same on every thread
  count.
- **3D cells**: a thin box of the cell's footprint (0.98 of the cell) falls from the top of the
  area's box. The first collider it meets is the ground (no hit: ground at the entity's
  height, as round worlds do; starting inside something: blocked); the hit normal is checked
  against `max_grade`. A box, not a ray, so a wall thinner than a cell still blocks it.
- **Steps and clearance (3D)**: a neighbour step higher than `step_height` is not walkable
  (decision 0485), and every cell within `clearance` of such a step is blocked, on both sides,
  so agents keep their bodies off walls and ledges. These blocks are a separate per-cell
  stamp in the grid's block counts, worked out from heights alone, so they are rebuilt after
  a snapshot without changing the snapshot format.
- **2D cells**: a box of the cell grown by `clearance` on each side; any collider touching it
  blocks the cell. 2D agents keep their own z and rotation.
- **When**: a new area is baked by `nav_bake` in `Stage::Effects`, after that tick's physics
  step. Agents on it report `Waiting` until then (one tick after load). Without physics the
  area is open at height 0 at once.
- **Re-baking** a flat area probes every cell of the 16 × 16 cell tiles within the radius
  plus the clearance, then re-checks steps one clearance further out: nothing else changes.
- **Corners on small cells**: an agent counts a route corner as passed within its radius only
  when the next corner is in sight from where it stands (or it is on the corner), because a
  flat grid's cells can be smaller than an agent; round worlds keep their rule and hashes.

## Alternatives

- Probing at load as round worlds do: sees no colliders (measured: the planet example's load
  probe finds no ground at all; see Consequences).
- Updating Rapier's broad phase at load: changes the pair order of every physics scene's first
  step, so every pinned physics hash.
- Ray casts at cell centres: miss walls thinner than a cell and posts between centres.
- Eroding by a distance field: more exact clearance, more code and memory; one stamp per cell
  within the clearance is enough at cell sizes up to the agent radius.

## Consequences

- A flat area costs one box cast per cell at bake: 65,536 cells in 15 to 36 ms on 4 cloud
  cores, once, on the first tick. Budget line in `crates/marionette-cli/tests/engine_budgets.rs`.
- Found on the way: a `NavSurface` with `probe` above 0 probes at load the same way and sees
  no colliders, so its cells only learn the ground from a later `rebake`. Fixing it moves the
  pinned round-world hashes; left for a navigation package to fix on purpose.
- Agents with colliders standing in the area at load count as ground; use `Direct` agents
  without colliders, or bake before they arrive.
