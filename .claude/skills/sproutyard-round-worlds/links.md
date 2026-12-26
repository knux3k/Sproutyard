# Links, costs, floors, sizes and routes from scripts

All opt-in, beside the `NavArea` or `NavSurface` and agents of the navigation skill. Without
them nothing changes.

## Ways the ground does not give: `NavLink`

On its own entity: `surface` (the area entity), `from` and `to` (world points on the
ground), `kind`, `cost` (metres added, so a slow ladder is taken only when it saves that
much), `both_ways`, `open`.

- Kind Jump, Drop or Ladder: routes may take it; agents walk to `from`, then move straight to
  `to` at their speed, carrying `NavCrossing` (`link`, `kind`) meanwhile: play the climb or
  jump from it. A drop is usually one way (`both_ways` false).
- Kind Door: `from` and `to` are the two side posts of a doorway. While `open` is false the
  doorway's cells are blocked; agents whose route went through plan again.
- Close any link with `open` false (from a script: `self.get("NavLink")`, change, `set`).
  Each end joins the open cell nearest it, so put ends on walkable ground, a little away
  from walls.

## Dearer or cheaper ground: `NavCost`

On an entity whose `Transform` centres a box (aligned with the area): `surface`, `size` (3D:
x, height y, z; 2D: x, y), `cost` (2 twice as dear, 0.5 a road; 0.1 to 50). Overlaps: the
larger entity id wins. Routes bend round dear boxes and along cheap ones; crowds' fields
read them too. On round worlds the box is a ball of radius `size.x / 2`.

## Water and bridges: `NavWater`, `NavDeck`

`NavWater` beside a flat 3D `NavArea`: `bands` (`depth` m, `cost` times normal, 0 closes),
`settle` (seconds; longer than the time between waves). `NavDeck` on the bridge entity
(`surface`, `width` x, `length` z, `top`): cells under it are open at its height. At least 1.5
cells wide, ends on walkable ground.

## Storeys: `NavFloors`

Beside a 3D `NavArea`: `count` floors per cell (2 to 8), `headroom` (metres free above a
floor, at least two steps). The area's `size.y` must reach above the highest roof. Floors
join where they meet within `step_height` (ramps, stairs) or by a link (ladders). An agent's
floor is the highest one at most a step under its feet, so keep `NavAgent.height` below the
headroom. Goals pick their floor by their height.

## Big agents: `NavSize`

Beside a `NavAgent`: `clearance`, metres kept from walls beyond the area's. A gap narrower
than both sides' clearance is shut to it (status Partial, then Unreachable). Agents of one
size share searches.

## Routes from scripts

`engine.navPath(area, from, to, clearance?)` gives `{ corners, length, complete }`: corners
on the ground, link ends among them. `engine.navReachable(...)` gives true or false. Both
give null while the area is not baked (the first tick) and once this tick's calls reach
`NavSettings.searches_per_tick`: ask again next tick, and keep calls per tick low.

## Check it

- `nav_path` with `clearance`: corners and `complete`.
- `nav_agents` with `ticks` set: every agent Arrived (or Unreachable when it should be).
- A scenario test (`sproutyard-test-game`) per door or route that matters, with its state
  hash.

## Ground that changes

A flat `NavArea` over `Terrain` or `TerrainTiles` that is dug or streamed: add
`NavGround` (`cells_per_tick` 2048, `cost_number` -1, or the index of the layer number
that is its step cost in percent, 0 = not walkable). Ground comes from the terrain, not
colliders (rocks and houses on it need `NavObstacle`); digs are re-read a few ticks later;
cells of unloaded tiles are closed and an agent aiming past them stops at the edge with
`NavGroundEdge`. Beside a `NavSurface` on a round world (round `TerrainTiles`, surface at
the planet's centre) rows and routes stand on the tiles; cells of unloaded tiles keep the
last ground read (never read: the sphere, open).
