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

## Not in this part

Round worlds' own weather (`WorldWeatherWater`), the counted sea (`sea_cm3`, `to_sea`
sinks), evaporation from wet ground and plants through a ground store, and the joint-totals
registry and `water_cycle_info` (numbers 0803 and 0804) are the package's next part.

## Cost

A pass visits each weather cell for phase changes and each fluid place twice (read and
trade); the carry is sub-steps times cells. Measured on the example (16 x 16 weather cells
over 64 x 64 fluid cells): see the package's proof line.
