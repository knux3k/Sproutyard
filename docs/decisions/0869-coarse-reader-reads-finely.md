# 0869: A coarse fluid field reads streamed ground finely

Date: 2026-12-24. Status: accepted. On decisions 0652 (WLD-19) and 0482 (PHY-10). Focus 3
(performance) and 1 (modularity).

## Problem

A fluid field's ground (`FluidGround::Ground { detail }`) is read at `detail` samples a cell
side. Streamed ground (`TerrainTiles`) answers a read from its coarse heights, the same loaded
or not, only when the read's cells are at least a tile's coarse step wide (4 m for 64 m tiles
of 1 m cells). Finer samples came from the loaded tiles alone and were walls elsewhere. So a
field of 8 m cells could use detail 2 at most, and one of 4 m cells only detail 1, over
ground that loads round the player while the water covers the whole world. Detail 1 fills
whole cells and the shore follows the cell grid.

A plain fallback (fine where loaded, coarse elsewhere) would make the water depend on what
each machine has loaded, so machines with different ground loaded would disagree.

## Decision

The ground seam gets `GroundAccess::coarse_heights(world, read, reader_mm, out)`: the read's
samples for a reader whose own cells are `reader_mm` wide. Streamed ground answers each sample
the way it answers cells that wide: when `reader_mm` is at least the coarse step, from the
coarse heights blended between their points (the code WLD-19 already had), loaded or not.
Otherwise, and for ground that does not stream, it gives what `heights` gives.

A fluid field reads its own ground through it, with its cell size. `heights` keeps its
refusal, so far views, navigation and fine fluid tiles still read the loaded tiles' own
heights.

Results that change: only fields whose cells are at least the coarse step and whose samples
are finer than it. Before, those read loaded tiles finely and walled off the rest, which
already depended on what was loaded. Detail 1 at any size and fields finer than the step read
the same as before.

## Costs and limits

A 1 km field of 8 m cells over 16 x 16 tiles, release, 4 cores:
- First tick: 27 to 34 ms at detail 1, 58 to 65 ms at detail 4.
- Pouring every tick: average 1.0 ms against 1.2 ms (p99 3.9 to 5.4 against 5.0 to 5.5).
- Memory: a volume table of 64 bytes for each uneven cell, at most 1 MB.

The fill follows the coarse heights blended between 4 m points, not the bumps between them.
Where the drawn ground differs from that, the terrain mesh cuts the flat water surface at its
own height, so the waterline still follows the drawn ground. Only the amount held in a shore
cell follows the smoothed heights.

A dig shows in the water only where it moves a coarse sample point (as for detail 1 before).
The ground refuses a dig over a tile that is not loaded.

## Tests

In `crates/engine-terrain/tests/coarse_field_detail.rs`:
- `a_coarse_field_read_finely_holds_the_same_water_with_any_tiles_loaded`: every tile loaded
  and none loaded give the same water bytes, and detail 4 fills differently from detail 1.
- `a_dig_changes_the_water_alike_with_different_tiles_loaded_round_it`: every tile loaded and
  only those round an anchor at the dig. A dig over a tile not loaded is refused and changes
  nothing.
- `tiles_loading_and_unloading_round_a_moving_anchor_leave_the_water_as_with_none_loaded`:
  the same bytes and total as a world that loads nothing.

With the field reading through `heights` instead, all three fail.
