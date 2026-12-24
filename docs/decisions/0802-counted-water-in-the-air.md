# 0802: Counted water in the air, flat part (WLD-23, as built)

Date: 2026-12-24. Status: accepted. On decisions 0423, 0424, 0477, 0800, 0801. Focuses 1
(modularity), 3 (performance).

## Problem

Package WLD-23 asks for vapour and cloud water as counted stores in the weather cells,
traded with a fluid field in exact amounts, so a world's lakes come from its weather and a
warmer world rains more. The weather's carry is semi-Lagrangian (a blend of the upwind
value), which does not keep a total, and the weather crate must not depend on the fluid
crate.

## Decision

- Opt-in resource `WeatherWater` {`field`, `kind`} beside `Weather`; the stores and their
  books in `WeatherWaterState` (two `u64` texts per 16 rows, wrapping zigzag differences,
  and started, evaporated and rained totals). Without the resource nothing changes: every
  pinned hash holds.
- The counted work runs once at the end of a pass, on one thread, on the new grid before it
  becomes the finished one, and nothing is traded in the middle of a pass. A load mid-pass
  therefore continues exactly, and the rows of a pass stay a pure function of the finished
  grid. The plan said the exchanges would run with the rows of the slice; that would put
  fluid edits in the middle of a pass and break that rule, for a cost that measures small
  (below).
- Transport: integer upwind fluxes per face from the mean wind of the face's two cells,
  `amount * q >> 16` with each face's share at most a quarter per sub-step, so a cell can
  never give more than it holds; up to 64 sub-steps a pass. The weather grid wraps (what
  leaves one edge enters the opposite one). The plan said walls; with walls a steady wind
  piles every cell's water against one edge, where it condenses and rains however dry the
  air, which no recipe can tune away. A wrap keeps the total as well as a wall does. The
  fluid field under it keeps its own walls (the area rule's "closed edges").
- Capacity: a pinned table of saturation vapour density per whole degree from -60 to +60
  (Magnus over water, stored as integers, blended linearly), times `air_depth_m` and the
  cell's area. Condensation above the recipe's `condense` share of it (lowered by low
  pressure as before), rain from cloud above `rain_at` of a full cloud (`cloud_full_mm`) at
  `drain_rate`, clearing below at `clear_rate`: the recipe's existing keys keep their
  meaning.
- Evaporation from the field's wet area under the cell: `evaporate_mm_day` at 20 C in calm,
  times dryness, times `sat(T) / sat(20)`, times `1 + evaporate_wind * speed`; never more
  than the air's room or the water there.
- The fluid side is one core seam, `FluidBulk` {`read`, `trade`} over a `BulkGrid`: each
  fluid place belongs to the weather cell its centre is in, so a call visits each place once.
  Take is in proportion to what places hold, give is spread by area, both through the
  fluid crate's exact `drain` and `spread`, and the field's ledger books what moved. What the
  field cannot take stays in the cloud.
- The cell's humidity, cloud and rain are derived from the stores after the trade, so
  clouds, rain drawing, reads and watches work unchanged. Paints of humidity and cloud are
  overwritten in this mode (water enters only as fluid).
- `weather_read` reports `water` in m3 (vapour, cloud, started, evaporated, rained, rained
  last pass). Error code `weather.water` for a store that cannot be read back.

## Round worlds (second part)

- `WorldWeatherWater` {`field`, `kind`, `hold_um`} beside `WorldWeather` on the entity with
  `RoundWorld`; its stores in `WorldWeatherWaterState` on the same entity (the same fields
  as `WeatherWaterState`, text per 16 strip rows). `field` 0 is the field on the world's own
  entity, where a round field must sit.
- Carry: the faces between strip cells are listed once at load from the core edge table
  (each cell's four steps, kept from the lower-numbered cell), so a face across a cube edge
  or at a corner is one face like any other. A face's share is the mean of the two cells'
  winds out through it, each read along its own face axes (`a` out through its step minus
  `b` out through its step back), so no frame is turned. The quarter rule, sub-steps and
  exactness are the flat grid's. Cells count as `cell_m` squared (nominal area): a cube cell
  near a corner is smaller on the sphere, which moves where water condenses slightly, never
  the totals.
- Trade: `BulkGrid` gained `faces` (0: flat as before). With `faces` above 0 the grid is a
  face strip and a fluid place belongs by its share of its own face, so a fluid face of
  `cells.z * cell_mm` (within 2 % of the quarter circle) and the weather's exact quarter
  circle meet without a seam. A face grid trades only with a round field and a flat grid
  only with a flat one.
- `hold_um` (flat and round): rain leaves the cloud as it falls and waits in the cell
  (`held_rain`); evaporation the air would take waits as `owed_vapour` (still in the field).
  A cell trades once either reaches `hold_um` over its area; 0 trades every cell every pass.
  The air's water is vapour, cloud and held rain (`totals` adds it last; `weather_read`'s
  `water` adds it seventh), so the joint total stays equal, not close. Both stores are left
  out of the saved text while they are empty.
- The fluid keeps each bulk grid's places by cell between calls (rebuilt when the grid or
  the open fine tiles change; runtime only), reads cells in parallel, and syncs tile shadows
  once per trade instead of once per cell.

## Not in this part

The counted sea (`sea_cm3`, `to_sea` sinks), evaporation from wet ground and plants through
a ground store, and the joint-totals registry and `water_cycle_info` (numbers 0803 and 0804)
are the package's next part.

## Cost

A pass visits each weather cell for phase changes and each fluid place twice (read and
trade); the carry is sub-steps times cells. Measured on the example (16 x 16 weather cells
over 64 x 64 fluid cells): see the package's proof line.

Round world of 1,300 m radius, every face sea 2 m deep: weather 32 cells a face (6,144
cells, a pass every 16 ticks), fluid 255 cells of 8 m a face (390,150 cells, every 4
ticks), release build on 4 cores, without the plan's bands:

| | mean tick | worst tick |
|---|---|---|
| no counting (the sea asleep) | 0.14 ms | 0.31 ms |
| counted, `hold_um` 0 | 12.1 ms | 51 ms |
| counted, `hold_um` 2000 | 10.3 ms | 59 ms |

- The bulk read of 390,150 places went from 10.6 ms to 1.3 ms with places kept by cell.
  The trade of every place is 35 ms on one thread; with `hold_um` 2,000 only the cells due
  trade and the pass's last tick fell from 20 to 26 ms to 9 to 13 ms.
- The rest is the sea itself: rain of 0.1 to 0.4 mm and evaporation of 0.2 mm a pass in
  that recipe (time scale 20,000) are real slopes, so every chunk of an all-sea world is
  awake on every fluid step (about 40 ms a step there without bands). Holding water back
  does not let it sleep: the cells due each pass are spread over every 32-cell chunk. Cost
  scales with wet places a pass touches and with the sea's awake chunks, as the fluid's
  own cost does; a world of land and lakes pays for its lakes. Bands (decision 0863) spread
  the step over the fluid's ticks.
- Tests: `crates/engine-weather/tests/water.rs` (round: equal joint total every pass and
  rain on all six faces; a warmer world rains about 20 % more and has a 20 % wetter wettest
  pass on two seeds; one hash on 1 and 4 threads and after a load mid-pass; held water
  through a load; a broken store refused), unit tests in `water.rs` (four faces a cell for
  1, 2, 5 and 8 cells a face; the carry keeps the sum; a wind carries water over a face
  edge).
