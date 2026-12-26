# Crowds in the thousands: agents as rows

One `Crowd` component holds a crowd's agents as rows in arrays (decision 0492): position,
velocity, goal, kind, a `tag` and two numbers the game owns. 10,000 rows on a 1 km area cost
about 2 ms a tick on four cores, 2,000 near the player. Use `NavAgent` entities for a few
dozen characters with components of their own; a `Crowd` for townsfolk, armies, traffic.

## Set it up

1. A `NavArea` or `NavSurface` entity, and `NavObstacle`s as usual (round-worlds skill).
2. An entity with `Crowd`: `area` (that entity), `capacity` (up to 100,000), `kinds`
   (`name`, `speed` m/s, `radius`, `draw`: an entity with a `CrowdDraw`, or null;
   `walk_clip`, `idle_clip` in that bake), `goals` (world points, by index, up to 64),
   `arrive_distance`. Leave `state` empty.
3. Rows: `CrowdSpawn` entities (`crowd`, `count`, `per_tick`, `at`, `spread`, `goal`,
   `kind`, `tag`) add them over the first ticks; or `crowd_add`, `engine.crowdAdd`.
4. Detail by distance: the scene resource `WorldCells` with `bands` (metres) and a
   `StreamAnchor` on the player (operations `world_cells_*`). Band 0 rows steer round
   each other; band 1 walk the field without avoidance; farther ones move a pass at a time
   (every half second) and are counted per cell. Without `WorldCells` all rows are band 0
   (dearest): keep band 0 to what the player sees.
5. Drawing: give the kinds a `draw` entity with a `CrowdDraw` (skill
   `sproutyard-animate-model`, `anim_bake_crowd`).

## How they route

Rows with the same goal share one flow field, built over the whole area a slice a tick
(`CrowdSettings.field_cells_per_tick`, 32,768; 8 ticks for 1 km at 2 m). Rows wait (status
`waiting`) until their goal's field exists. When cells change (an obstacle moves, a rebake)
every field on the area is built again; rows follow the old one, so a new wall reroutes within
`cells / field_cells_per_tick + 1` ticks. A crowd keeps at most 16 fields; more goals take
turns, so rows wait longer.

A row can head for a place of its own (0821): a point, a row or an entity it follows
(`crowd_send`, `engine.crowdSend(crowd, row, {x, y, z} | {row} | {entity})`). Its goal reads
`65535`; a shared goal ends it. Routes queue, `CrowdRouteSettings.searches_per_tick` (8) a
tick. Many rows, each to its own point, in one call: `engine.crowdSendMany(crowd, rows,
points)`, `crowdAddMany(crowd, points, goal)`; ops take `to_points`, `points`. Who stands near
whom (0823): `crowd_near`, `engine.crowdNear(crowd, rows, radius, max)`, nearest first;
many rows a call.

Statuses: `waiting`, `moving`, `arrived` (stands; others pass through), `blocked` (no way
from where it stands; tries again when cells change), `out` (taken out).

## The game gives meaning

- Operations, on a live session: `crowd_add`, `crowd_remove`, `crowd_goal` (rows by index
  or by filter: `from_goal`, `kind`, `tag`, `near` [x, y, z, r]), `crowd_take` (a row out as
  an entity, or `put` it back). `crowd_info` (session or scene + ticks): rows per status,
  band and goal, the busiest cells with rows per goal, fields built, one `row`.
- Scripts: `engine.crowdAdd(crowd, at, goal, kind?, tag?)`, `crowdRemove(crowd, row)`,
  `crowdGoal(crowd, goal, filter?)`, `crowdCount(crowd, filter?)`, `crowdRow(crowd, row)`,
  `crowdTake(crowd, row)` (an entity with a `Transform` and a `CrowdMember`),
  `crowdPut(entity)`: the row again. Destroying it removes it.
  `crowdPace(crowd, row, pace)`: times its speed (0950).
- Events in the log: kinds "crowd_arrived" and "crowd_blocked" with `{row, goal}`, at most
  `CrowdSettings.events_per_tick` (64) per crowd and tick.
- Rust: `engine_nav::crowd::{add_rows(_at), remove_rows, set_goal, send_row(s),
  send_rows_each, near_rows, count, row_view, take, put, summary}`.

## Check it

- `crowd_info` with `ticks`: arrived reaches the row count; `blocked` stays 0.
- `perf_sim` with a `warmup` bringing the crowd near the anchor.
- A stability mode for the scene (`sproutyard-test-game`).
