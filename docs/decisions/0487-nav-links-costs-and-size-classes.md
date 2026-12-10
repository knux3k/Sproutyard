# 0487: Links, costs and size classes on the cell grid

Date: 2026-12-10. Status: accepted. Package NAV-2.

## Decision

Links, area costs and agent sizes are three optional components that add to the navigation
grid (decision 0485) without changing its shape:

- `NavLink { surface, from, to, kind, cost, both_ways, open }`. A jump, drop or ladder is an
  extra one-way edge (two with `both_ways`) between the open cells nearest its two world
  points, kept in a sorted list beside the eight neighbour slots. It costs its straight
  length (never less than the search estimate between its cells, so the estimate stays a
  lower bound) plus `cost` metres. Searches walk it after the slots; the goal-rooted shared
  search walks it backwards. Smoothing never pulls a route across a link: each walked
  stretch is smoothed alone, so both ends stay corners, and agents cross it in a straight
  line at their own speed with no avoidance, `NavCrossing` on them meanwhile. A `Door` link
  adds no edge: while `open` is false it blocks the cells within the area's clearance and
  half a cell of its line, one stamp per cell like an obstacle.
- `NavCost { surface, size, cost }`: a box (a ball on round worlds) that sets the step cost
  of its cells to `cost` times normal, 0.1 to 50, kept as a percentage per cell. The
  estimate is scaled by the smallest percentage, so it stays a lower bound with roads. Where
  costs exist, a smoothing shortcut must also be no dearer than the stretch it replaces
  (sampled line cost against the route's step costs), or a route bent round mud would be
  pulled straight through it.
- `NavSize { clearance }` beside a `NavAgent`: cells whose centre lies within `clearance`
  of a blocked cell's centre are closed to that agent. Each surface keeps the distance of
  every cell to the nearest blocked cell, measured by a Dijkstra from the blocked cells
  that touch open ones, out to the largest clearance asked for, and again when cells
  change. Agents of one clearance share searches; `clear` is one more search parameter.

Links, doors and cost boxes are placed again, all of them, when any of them changes or a
surface is probed; after a snapshot they are placed again from their components without
counting as a change. Without these components the link list, cost table and distances are
empty and every search, smoothing and hash is as before.

## Why

- One grid with extra edges keeps searches, crowds (NAV-5's flow fields read step costs, so
  cost boxes reach them) and smoothing as they are, flat and C-like: sorted vectors and a
  `u16` per cell, no graph objects.
- Doors as stamped cells, not edges, because a doorway is ground agents already walk; a
  closed door must take that ground away, which an edge cannot.
- A distance field per surface instead of a grid per size class: one `u32` per cell, built
  only where a sized agent walks, and any clearance reads it.

## Focuses

Modularity: three optional components, no field added to an existing one. Context: a
link, a box or a size is a few numbers in the scene. Performance: no cost per tick unless a
link, box, obstacle or cell changes; searches check one empty slice per cell without links.
Graphics: none.

## Rejected

- Cost as a multiplier of the walk weight (`u8`): it could make cells dearer but not a road
  cheaper than plain ground.
- Separate grids per size class: memory per class and every bake and rebake repeated.
- Links between surfaces: an agent belongs to one surface; a game joins two areas with one
  area that covers both (with `NavFloors` where they overlap).

## Consequences

- Crowd rows (NAV-5) do not take links. Round worlds take links and costs; flat areas and
  2D maps all three.
- `nav_path` takes `clearance`; `examples/nav-costs.scene.json` is the pinned cost example.
