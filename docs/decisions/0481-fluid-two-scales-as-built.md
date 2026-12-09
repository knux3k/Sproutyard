# 0481: Fluid at two scales as built: shadows, halos, seams by the coarse step

Date: 2026-12-09. Status: accepted. Package PHY-9 (design: decision 0719; core: 0477).

## Context

Decision 0719 asked for one coarse grid over the world and fine tiles where a simulated
`FluidFocus` is, with volume conserved across the seam, a wave crossing it about as fast as
at one scale, the same bytes on any thread count and after save and load, and fluid kept in
scene data. Building it on the PHY-5 grid left four questions: how the coarse step sees a
tile, how two tiles meet, how a tile meets coarse cells, and where edits go.

## Decision

- **Components.** `FluidFine { ratio, tile_cells, radius, keep_ticks, tiles }` on the field
  entity (defaults 16, 32, 48 m, 600 ticks): a tile is `tile_cells` fine cells a side and
  covers `tile_cells / ratio` coarse cells a side; the field's cell counts must divide by
  that and `cell_mm` by `ratio`. `FluidFocus { field, radius }` (radius 0 takes the
  field's) opens every tile within its radius; a tile stays while a focus is within radius
  plus one tile and closes `keep_ticks` after. `tiles` holds each open tile as
  `"<tx>,<tz>,<idle>|<chunk>;<chunk>"` with PHY-5 chunk strings.
- **Shadows.** A coarse cell under a tile is owned. It keeps the tile's sums per type
  (dissolved included), and its ground is set each sync to the tile's mean wet surface minus
  its depth (the lowest fine ground when dry), so the coarse step sees the tile's real level
  and a still lake stays still across the seam. Faces between two owned cells do not flow
  (`Grid::owned`). The ledger counts the tiles, not the shadows.
- **Tile to tile.** A tile grid has a one-cell halo ring (`Grid::halo`): before a step it
  holds copies of the neighbouring tiles' edge cells, or walls. The step is split in halves
  (`step_a`, `step_b`); between them the halos take the neighbours' new outflows, types with
  no room are refused on both sides alike, and a pipe into a tile that is not stepping this
  tick stops. Each face's pipe is then one integer out of one tile and into the other.
  Halos go back to walls after the step, so saved tiles hold only their own cells.
- **Tile to coarse.** Faces between owned and unowned cells flow in the coarse step, at
  coarse resolution, every `every` ticks. Between its halves the net per owned cell, face
  and type is read; after it, that much is added along the strip of fine cells on that face
  (lowest first) or taken from it (in proportion, the rest from the coarse cell's other fine
  cells). Dissolved types follow by difference. A shadow never sends more than its tile
  holds, so the seam is exact. Fluid a tile has no layer for is refused and counted removed.
- **Opening and closing.** Opening spreads each coarse cell's fluid, densest first, over its
  fine cells to a level, lowest ground first (integer search). A tile closes only when every
  coarse cell under it can hold its types; the shadows already hold its sums.
- **Edits at the finest scale.** `fluid_edit`, scripts, sources and sinks act on fine cells
  inside tiles and coarse cells elsewhere, weighted by area; shadows are set again at once.
  Samples, `fluid_read` points and floating bodies read the finest grid; `fluid_read` lists
  the open tiles (the `all` tool listing limit went to 413,500 for it: 413,062).
- **Cost.** Tiles step every tick, in parallel, a tile per job (`Jobs::for_each_mut_heavy`;
  each job sees only its own grid). A tile none of whose cells moved, and whose neighbours
  did not, sleeps. Walls never count as a new type's front (that made every tile refuse
  every tick).

## Measured (cloud Linux, 4 cores)

Ledger exact over a focus walking 20,000 ticks through a flood (84 tiles opened and closed);
a dam-break wave reaches a probe inside a tile at tick 384 against 401 in a field fine
everywhere (4%); two foci share tiles and water crosses between tiles at fine resolution; a
still lake stays within 1 mm across seams with coarse grid and tiles asleep; one hash on 1
and 4 threads and after save, load and continue. Decision 0719's reference size, 16 moving
tiles of 32 x 32 over a 64 x 64 coarse field: 2.0 ms a tick (4.3 ms before tiles ran in
parallel and before walls stopped counting as fronts); budget 3 ms. The 0.1 to 0.3 ms that
0719 guessed is not reachable: a moving cell costs about 0.25 us a core (PHY-5).

## Not done

Bodies in tiles float but push nothing aside (displacement is coarse only, and not under a
tile); coarse cells keep no volume-to-level table, so on uneven ground the shadow level is a
mean (PHY-10); a source or sink inside a tile acts every coarse step, not every tick.
