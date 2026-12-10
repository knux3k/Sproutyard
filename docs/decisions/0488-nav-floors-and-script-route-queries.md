# 0488: Several floors per cell, and routes for scripts

Date: 2026-12-10. Status: accepted. Package NAV-2.

## Decision

**Floors.** `NavFloors { count, headroom }` beside a 3D `NavArea` makes its grid `count`
copies of the rectangle (cell `layer·w·h + row·w + column`). The bake drops a thin box from
the top of the area as before; where it lands is the column's top floor. The box then moves
down through what it landed on, a stride at a time, until an overlap query finds it free,
and drops again, until `count` floors or the bottom. A floor with less than `headroom`
(at least two steps) under the one above is skipped. Absent floors have height `ABSENT`
and weight 0. Neighbours are linked by height, not by slot: each floor cell's neighbour in a
next column is that column's floor within one step of it, so a storey joins the ground only
by a ramp or a link. A point's cell is the highest floor of its column at most a step above
the point. A floor cell is a ledge when a next column inside the area has no floor within a
step of it; cells within the clearance of a ledge along their floor are blocked.

**Script routes.** Scripts get `engine.navPath(surface, from, to, clearance?)` and
`engine.navReachable(...)` through a core resource, `NavAccess`, that navigation inserts, so
scripts do not depend on it. Each call is one A* search capped by
`NavSettings.search_budget`; a tick allows `NavSettings.searches_per_tick` calls (counted
against the simulation tick, so a restored snapshot counts the same) and gives `null` past
that, as it does while the area is not baked yet.

## Why

- Layers of the same rectangle keep every flat-grid function (search, smoothing, steering,
  sliding) working on a cell index and its eight slots. The only new rules are how a point
  picks its floor and that lines of sight walk linked neighbours column by column.
- Dropping a box and pushing it through what it hit needs only the two queries physics
  already offers (shape cast and overlap), on any collider shape.
- Settings that already cap agents' searches also cap scripts', so one number bounds the
  searches of a tick; no field is added to `NavSettings` (it would change hashes).

## Focuses

Modularity: opt-in component, no change for one floor; scripts reach navigation only
through core. Context: two numbers in the scene. Performance: a layered bake costs about
`count` casts and a few overlaps per column, only at bake and rebake; a search is the same
work per cell. Graphics: none.

## Rejected

- A navigation mesh of polygons: a second representation for every search and rebake.
- Voxel spans as in common mesh bakers: more memory per column than a few floor heights.

## Consequences

- `examples/nav-floors.scene.json` (two floors, a ladder link, a doorway with a door link,
  agents up, down and under), `nav-floors-door.scene.json` (a script shuts and reopens the
  door), `nav-floors-query.scene.json` (scripts' queries and their cap), their scenario
  tests, and the stability mode `nav-floors`.
- `bake_with` on a layered area sets one floor (layer 0). When a goal cannot be reached, the
  closest place on a layered grid counts height as well as distance across. Crowds on layered areas are unchecked.
