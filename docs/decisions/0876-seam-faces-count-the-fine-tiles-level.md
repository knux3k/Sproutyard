# 0876: Faces at the seam of fine tiles count heads as level by the tiles' own threshold

Date: 2026-12-25. Status: accepted. On decisions 0481 (PHY-9) and 0477. Focus 3 (performance).

## Problem

A cell's water holds whole cubic centimetres, so the smallest step in its level is one
cubic centimetre over its area: 0.25 µm in a 2 m cell, 16 µm in a 25 cm fine cell. Every
grid counts a head difference up to `still_um` (about two such steps) as level, so water
at rest stops moving and its chunks fall asleep.

Over sloping ground a fine tile at rest therefore stands up to a few hundredths of a
millimetre off level. The coarse cells under the tile take the mean of the tile's water
surface, so they differ by that much too, while the coarse grid's own threshold is 4 µm.
The coarse grid read those leftovers as a slope across the seam and kept a current going
in at one side of the tile and out at the other for ever: a lake on a slope with a tile at
its shore never slept, and the tile kept stepping every tick (512 fine cells in the test).
On flat ground the leftovers are zero and the same lake slept at once.

## Decision

On a coarse face that touches a cell owned by a fine tile, a head counts as level up to
the larger of the coarse `still_um` and the fine tiles' (`Grid::seam_still_um`, set when a
tile is owned). Faces between two cells that no tile owns keep the coarse threshold, so a
field without tiles steps the same bytes, and water still flows across the seam as soon as
the head is more than a few hundredths of a millimetre.

Rejected: comparing the edge cells of a tile against the coarse neighbour instead of the
mean. It needs per-edge reads in the seam step and changes the seam's volume bookkeeping;
the dead band fixes the endless current with one comparison.

## Results

The lake over a 2 m slope with a tile at its shore or in deep water now sleeps after
6,750 ticks. Fields without fine tiles and the drift scene keep their bytes. The two
fluid-surfaces scenes, which have tiles, change bytes (their 900-tick hash is re-pinned)
and draw the same picture within the reference check.

## Tests

`crates/engine-fluid/tests/fine.rs`, `a_lake_over_a_slope_settles_and_its_tiles_sleep`
(fails without the change), the other fine-tile tests (the wave across the seam, the still
lake, hashes after save and load) and `examples/fluid-surfaces-{wide,oil}.test.json`.
