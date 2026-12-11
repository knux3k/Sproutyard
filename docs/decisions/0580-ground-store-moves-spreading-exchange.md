# 0580: Ground stores: exact moves, spreading in pinned order, the fluid exchange

Date: 2026-12-11. Status: accepted. Package WLD-16 (ground stores), on decisions 0355, 0579
and 0719. Focuses 1 (modularity), 2 (tokens), 3 (performance).

## Context

An amount that builds up is an integer and every move of it is exact (area rule of
`roadmap/world-2.md`). The package asks for give, take and move with what really moved,
a ledger per store, spreading as a slow system that is the same on any thread count,
threshold events and a call pair with fluids that loses nothing.

## Decision

- **One edit shape**: a circle of `radius` metres; cells whose centre lies in it take part,
  in row order (radius 0: the cell under the point). `amount` is units per cell, uniform:
  a falloff would make the amount a cell gets depend on rounding, and a game that wants one
  sends several circles. Cells of unloaded tiles are left out; a shape with no loaded cell
  is refused with `terrain.tile_unloaded`.
- **Modes**: `give` (up to the room under the cap), `take` (up to what is held), `move`
  (to another store of the same cell size, up to what is held and what fits there), `soak`
  and `spring`. Each returns the units that moved. The ledger per store is
  `started` (what start recipes put in made tiles, each tile counted once), `given` and
  `taken`; `started + given - taken` is the amount over every made tile, and a move counts as
  taken from one store and given to the other.
- **Spreading**: one module slow system `terrain.stores` with a period of 16 ticks; a unit
  is one row of one spreading store in one loaded tile, in a pinned order (grounds by scene
  id, tiles by key, stores in order, rows top to bottom). Along a row each cell is evened with
  its right and lower neighbours, pair by pair: `difference * spread / 512` moves toward the
  lower cell, held to the room it has. The pass runs on one thread, so the thread count can
  never change it; 4,096 cells a tick cost far under the 0.1 ms the package allows. Pairs
  reach into a loaded neighbour tile; on a round world they stop at a face's edge (the next
  face's grid is turned), which is left as a known limit.
- **Thresholds**: up to eight per store; a cell that crosses one, by any change, raises
  `ground_store_crossed` with the store, the cell's centre, the threshold and the direction.
  At most 32 a tick; the rest are counted (`dropped_events` in `terrain_store_info`).
- **The fluid exchange**: `FluidAccess` gains `add_cm3` and `remove_cm3`, whole cubic
  centimetres, and a store gains `cm3_per_unit`. A soak takes up to the room times
  `cm3_per_unit` from the fluid over the cell (a circle of half a cell), keeps whole units and
  puts the rest back; a spring adds the units' fluid and takes back any part of a unit that
  fitted. Both ledgers therefore sum to the start in cubic centimetres. The game decides when
  and how fast; the engine never soaks by itself.
- **Seam and scripts**: `GroundStoreAccess` (read a rectangle at the reader's cell size into
  its own slice, a version per store tile, this tick's changed rectangles, edits);
  `engine.groundStore` and `engine.groundStoreEdit` for scripts; operations
  `terrain_store_edit` (which also defines stores, every field but the name optional),
  `terrain_store_read` and `terrain_store_info`.

## Why not

- Spreading on the job pool: the rows of a pass touch their neighbours, so a parallel pass
  needs two buffers or a colouring, which costs memory for work that is already cheap.
- Fractions of a unit in a soak: any rounding there would make or lose fluid.
