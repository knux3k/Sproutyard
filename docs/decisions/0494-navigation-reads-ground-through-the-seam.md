# 0494: Navigation reads its ground through the ground seam, a capped number of cells a tick

Date: 2026-12-12. Status: accepted. Package NAV-6.

## Decision

A flat 3D `NavArea` (one floor, not 2D) with a new optional component `NavGround` beside it
takes its ground from the core ground seam (`GroundAccess`, decision 0430) instead of box
casts. Without `NavGround` an area behaves, and scenes hash, as before.

- Reads: one rectangle read of heights and layer weights per change, at the area's own cell
  size, into reused buffers, with a one-cell border for the slope at its edge. An area turned
  about Y reads cell by cell. Local height is the world height minus the entity's Y.
- A cell is closed when there is no ground under it (`NO_GROUND`: a tile not loaded, past the
  terrain), when the ground is steeper than `max_grade` (central differences of the heights),
  or when its heaviest layer is not walkable; steps above `step_height` close the cells round
  them as on any flat area.
- Changes: in the effects stage (after the logic stage, where strokes are made and tiles
  load) the area queues the cells under each rectangle the seam reports changed, and reads
  them oldest first, `cells_per_tick` at most (default 2,048, whole rows, at least one row).
  A rectangle the queue already holds is skipped; past 256 waiting rectangles a new one is
  merged into the newest, so nothing is dropped and memory is bounded. The first read of the
  whole area happens in the effects stage of its first tick, like a probe after the physics
  step (decision 0489), so it does not depend on the order modules start.
- Costs: `cost_number` picks which of each layer's numbers (the per-layer table the game
  gives the ground) is its step cost in percent; a cell's cost is the weighted mean of its
  walkable layers, rounded in integers, clamped as `NavCost` (10 to 5,000). These costs lie
  under the `NavCost` boxes (NAV-2), which still win inside their boxes.
- Edges: a goal where the area has no ground is aimed at through the first ground cell on
  the straight line back toward the agent; the route is partial (status `Partial`, then
  `Unreachable` at the end), and the agent gets `NavGroundEdge { goal }` while that holds.
  Script and tool routes report the route as not reaching the goal.
- Saves: the queue, the costs and whether cells were read since the last navigation step
  are appended to the module's save after its old fields, only when an area follows the
  ground, so other saves keep their bytes and old saves load.

## Why

- The seam is the engine's one way to read ground without depending on the terrain crate
  (decision 0333); casts against a height-field collider cost more per cell and see the
  collider only after the physics step.
- A cap per tick turns a large dig into a bounded cost per tick, the same on every machine
  and thread count; oldest first keeps the order of changes, so a later small edit never
  overtakes an earlier large one.
- Whole rows keep each read one rectangle (one seam call), which is what makes it cheap.
- New components (`NavGround`, `NavGroundEdge`) instead of a field on `NavArea` or a new
  `NavStatus` variant: both would change every hash or the promised shape
  (COMPATIBILITY.md).
- Aiming at the first ground on the line to the goal: with tiles the goal can be kilometres
  past the loaded ground, beyond any search for a nearest open cell.

## Consequences

- Colliders standing on the ground (rocks, houses) are not seen by an area that follows the
  ground: block them with `NavObstacle`, or leave `NavGround` off and keep the casts.
- Layer numbers are read once per change, at the middle of its rectangle: one rectangle lies
  on one terrain, whose layer table is one for all its tiles.
- Agents with an open route keep it when ground changes elsewhere; only agents whose route
  crosses closed cells, and partial ones, plan again (as for obstacles).
- Measured (release, 4 cloud cores, `engine_budgets` `nav_ground_budgets`): 0.56
  ms in all for a 64 by 64 cell dig over the ticks it takes; still ground 0.013 ms a
  tick.
