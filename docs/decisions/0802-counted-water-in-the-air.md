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

- `WorldWeatherWater` {`field`, `kind`, `hold_um`, `calm`} beside `WorldWeather` on the entity with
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
- The carry of a round world is spread over the pass: when a pass ends its winds (after
  painted changes) set each face's share and the sub-steps, and each slice of the next pass
  runs its part of them, the rest at that pass's end before the phase changes. Water so
  moves with the winds of the weather on show. The plan and the steps done follow from the
  saved grid and row, so nothing more is saved and a load mid-pass continues the same.
  A flat grid still carries at its pass's end.

## Even deposits over calm water (`calm`)

The study behind it: 0.05 mm added to one 256 m chunk of a sleeping 1.3 km sea kept it awake
for 1,937 fluid steps (41,000 chunk steps, 23.5 s of CPU); 0.5 mm had not settled after
10,000 steps; 1 mm laid evenly over the whole sea cost one step and the sea slept again. So
rain and evaporation laid cell by cell keep a sea ringing for minutes, and the cost of the
counted cycle on a wet world was the sea's own motion, not the bookkeeping.

- `calm` (on `WeatherWater` and `WorldWeatherWater`, off by default; `BulkGrid::calm` in the
  core seam) lets the fluid lay each trade's share over water at rest as one even change per
  connected calm body. A game that wants rain to land where it falls leaves it off.
- A calm body: coarse cells joined through their four faces (across cube edges too) that
  hold only the type, nothing dissolved, no level table, are not under a fine tile and send
  nothing through any face. That last test reads the saved flows, never the awake flags,
  which a load does not keep (it wakes every wet chunk): a run and the same run loaded just
  before a trade find the same bodies. Every cell of a sleeping chunk sends nothing.
- Each weather cell's take is split by water and its give by area between the bodies under
  it and the rest; a cell wholly on one body gives it all. Each body's net is laid evenly
  (the same to each cell, the remainder one each to the first in cell order); a take first
  takes the same from each cell, then what the shallow ones lacked from the rest, so a
  shallow edge dries first. What a body could not supply comes off its cells' reported
  takes in cell order, so the books stay exact. The rest trades as before.
- A body's shore (cells beside a non-wall cell outside it) is checked after each change:
  where the body now stands above dry ground beside it, or below wet water beside it, both
  cells wake, so a lake that rises over a wall floods it and two lakes join. Deposits leave
  awake flags as they were.
- Bodies are kept per chunk of 32 x 32 cells and between trades. Each chunk holds its calm
  pieces (cells joined inside it by union-find in index order); a chunk wholly calm (with
  plain neighbours) is one piece and a chunk with no calm cell has none, without the search.
  The grid marks a chunk touched when a step covers it or a cell in it is woken, walled,
  copied or given ground; a trade searches again only the touched chunks (in parallel, each
  cell's piece written back by bands of chunk rows), then joins pieces across chunk borders.
  Each pair of neighbouring chunks keeps the pieces its border joins and its cross-border
  shore cells, read again only when one of its chunks was searched; the join itself is a
  union-find over pieces. Bodies are numbered by their lowest piece. Each weather cell keeps
  the pieces its places lie in, worked out again only over searched chunks. The result is
  what a whole search gives, and a debug build checks that at every trade.
- The deposit is a plain change of each cell's one slot, in parallel over pieces of the
  body (disjoint slot runs, so threads cannot change a bit).

Tests: `crates/engine-fluid/tests/calm.rs` (rain on two separate lakes stays with each and
wakes nothing, evenly; two lakes that rise over a wall wake their shores, join, take rain
as one, part again when evaporation dries the water over the wall, and every cubic
centimetre given or taken is in the total; evaporation dries a shallow shelf first and a
take larger than the lake reports what was there; a sea over all six faces of a round world
rises evenly and stays asleep). `crates/engine-weather/tests/water.rs`: a calm sea under the
counted cycle stays asleep for 30 passes with an equal joint total, and a save while cells
owe evaporation, and one a tick before a pass ends, load and continue to the same text.

## Not in this part

The counted sea (`sea_cm3`, `to_sea` sinks), evaporation from wet ground and plants through
a ground store, and the joint-totals registry and `water_cycle_info` (numbers 0803 and 0804)
are the package's next part.

## Cost

A pass visits each weather cell for phase changes and each fluid place twice (read and
trade); the carry is sub-steps times cells. Measured on the example (16 x 16 weather cells
over 64 x 64 fluid cells): see the package's proof line.

Round world of 1,300 m radius, every face sea: weather 32 cells a face (6,144 cells, a pass
every 16 ticks), fluid 255 cells of 8 m a face (390,150 cells, every 4 ticks), release
build on 4 cores of a shared cloud machine, without the plan's bands:

| | mean tick | worst tick |
|---|---|---|
| no counting (the sea asleep) | 0.14 to 0.19 ms | 0.31 to 0.51 ms |
| counted, `hold_um` 0 | 12.1 to 13.4 ms | 51 to 66 ms |
| counted, `hold_um` 2000 | 10.3 ms | 59 ms |
| counted, `calm`, `hold_um` 0 | 0.96 ms | 10.1 ms |
| counted, `calm`, `hold_um` 2000 | 0.79 to 0.86 ms | 7.8 to 10.0 ms |

- With `calm` the sea sleeps through every pass. Kept bodies brought these down (same run,
  `calm`, `hold_um` 0): mean 1.1 to 0.83 ms, p99 6.4 to 3.0 ms, worst tick 7.8 to 3.5 ms.
  At rest a trade's search costs about 0.1 ms (was 0.5) and matching weather cells to
  bodies 0.1 (was 1.7). With water moving (a hand's worth poured every 4 ticks), the search
  is at most 1.0 ms a trade (was 2.6) and the matching at most 0.25 (was 1.6); the fluid's
  own step of the moving chunks costs far more there. A whole search, at the first trade
  after a load, costs 6 to 7 ms once (390,150 cells in parallel, limited by memory speed).
- What is left of a pass's last tick: the bulk read, the even deposit over every sea cell
  (1.0 to 1.5 ms, limited by memory speed, so more threads do not help), the carry's last
  sub-steps (0.3 to 0.4) and the phase changes (0.3). The carry (64 sub-steps of 12,288
  faces, 5 to 6 ms when it ran at the pass's end) runs about 0.3 ms on each tick of the pass.
- Next step if a game needs a worst tick under 3 ms: spread the even deposit over the next
  pass's slices. A deposit in progress then has to be saved (old saves load with none
  pending), so a load mid-deposit continues it the same way.
- Read and trade stay on one tick: a read kept for a later tick would have to be saved, or
  a load between them would trade differently.
- The bulk read of 390,150 places went from 10.6 ms to 1.3 ms with places kept by cell.
  Without `calm` the trade of every place is 35 ms on one thread; with `hold_um` 2,000 only
  the cells due trade and the pass's last tick fell from 20 to 26 ms to 9 to 13 ms.
- Without `calm` the rest is the sea itself: rain of 0.1 to 0.4 mm and evaporation of 0.2 mm
  a pass in that recipe (time scale 20,000) are real slopes, so every chunk of an all-sea
  world is awake on every fluid step (about 40 ms a step there without bands). Holding
  water back does not let it sleep. Cost scales with wet places a pass touches and with the
  sea's awake chunks, as the fluid's own cost does; with `calm`, with the places a pass
  touches and the cells of the bodies it changes.
- Tests: `crates/engine-weather/tests/water.rs` (round: equal joint total every pass and
  rain on all six faces; a warmer world rains about 20 % more and has a 20 % wetter wettest
  pass on two seeds; one hash on 1 and 4 threads and after a load mid-pass; held water
  through a load; a broken store refused), unit tests in `water.rs` (four faces a cell for
  1, 2, 5 and 8 cells a face; the carry keeps the sum; a wind carries water over a face
  edge).
