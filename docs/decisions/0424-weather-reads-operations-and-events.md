# 0424: Weather reads, operations and events

Date: 2026-12-09. Status: accepted. Focuses 1 (modularity), 2 (tokens), 3 (performance).
Roadmap package WLD-14. The field itself: decision 0423.

## Context

Games, the fluid packages, scripts and agents must read the weather field (decision 0423),
steer it, and hear when it changes at a place they care about, without depending on the
weather crate and without unbounded output or work.

## Options

1. One operation per question (`weather_sample`, `weather_read`, `weather_set`, a watch
   list), as the module plan first listed. Simple to find, but every operation costs bytes in
   the tool listing every agent loads.
2. Two operations: a read that answers points, a rectangle and a summary, and a paint; events
   from a component on entities.
3. Polling only: games read a cell every tick and compare. Wasteful, and two scripts compare
   differently.

## Decision

Option 2.

- `weather_read`: size, passes, the pass under way, totals (mean cloud, rain over the grid in
  m3/s, raining cells, mean warmth); `points` (at most 32) in shown units (wind m/s, cloud and
  humidity 0 to 1, rain mm/h, warmth C, snow); `rect` {x, z, cell_m, nx, nz} (at most 1024
  read cells) of one quantity in grid units. A sample is a point of `weather_read`, so the
  plan's `weather_sample` is not a separate operation; scripts keep `engine.weatherSample`.
- Rectangle reads take read cells of whole metres at any size and position. Each grid cell
  counts by its overlap in square metres, computed exactly in integers. Rain is the sum of
  rate times area (nm/s times m2 = mm3/s), so reads at any two cell sizes over the same
  ground sum to the same rain, bit for bit: what a fluid game turns into sources (1000 mm3 =
  1 cm3, the fluid unit). Other quantities are the mean over the part inside the grid,
  rounded down. The read fills a caller's array and allocates nothing else.
- `weather_set` paints a circle, a rectangle, a front (a segment with a width) or every cell,
  in shown units. Between passes it applies at once; during a pass it waits (`pending`, at
  most 64) for the pass's end, so the rows done stay a function of the finished grid and a
  load mid-pass gives the same bits. Wind and rain are worked out again each pass; paints set
  cloud, humidity and warmth for lasting effect.
- `WeatherWatch { quantity, above }` on an entity with a position raises `weather_above` or
  `weather_below` (detail: quantity, value, line) when its cell crosses the line at the end of
  a pass, at most 64 a pass by scene id. The end of a pass iterates a query state built once
  at load, never a new query.
- Scripts and other modules use the same functions through core's `WeatherAccess` (sample,
  read, paint, wind at a point), the pattern of `FluidAccess`. Script errors are
  `script.no_module` and `script.bad_value`.

## Consequences

- Two operations add about 4 KB to the full tool listing (2.3 KB `weather_read`, 1.7 KB
  `weather_set`, after folding samples and their units into arrays): the all and all-lean
  listing limits go to 418,000 and 217,000 bytes (417,073 and 216,321 measured,
  `--all-features`).
- Measured on a 4-core Linux cloud container, release: a tick of a 256 by 256 field with six
  centres, 16 rows a tick, 0.24 to 0.28 ms (0.18 ms without centres), one allocation a tick
  beyond a scene without weather. Budget `engine_budgets weather_budgets`: 0.4 ms.
- The global `Wind` of PHY-7 is not written until PHY-7 is on main (pending part of WLD-14);
  `WeatherAccess::wind` answers per point meanwhile.
