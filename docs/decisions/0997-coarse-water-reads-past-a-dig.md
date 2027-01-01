# 0997: Coarse water reads the ground past the edge of a dig

Date: 2027-01-01. Status: accepted. Package NET-24 (`roadmap/network-3.md`). Corrects 0869 and
extends 0983.

## Problem

Water on cells as coarse as a terrain tile's coarse samples (a sixteenth of a tile's side) gets
heights blended between those samples. A changed sample moves them up to a whole coarse step away.
The rectangle a ground edit lists reaches one ground cell past the changed vertices (0983), so water
cells beside a dig kept the old ground. A loaded state reads all ground again: a run restored from a
snapshot, and so a player who joins a shared world late, parted from the others at the next step.
The snapshot check of `examples/shared-world.scene.json` found it: water on 4 m cells over tiles of
64 cells of 1 m.

## Decision

- The reader widens the rectangle, not the edit: `GroundRect::for_cells(cell_mm)` adds one reader cell
  on each side. Coarse answers are only given to cells at least a coarse step wide, so that is
  always enough, and readers with fine cells are not told of ground that did not move.
- Water does so for its `Ground` seam. Blocks keep their exact rectangles.
- Navigation already reads one cell further, for slopes. The same test passes for it without a
  change, so it keeps its margin.

State hashes of runs that dig beside water on such coarse cells change. Others keep theirs: reading
unchanged ground again moves nothing.

## Checked

`engine-terrain --test coarse_dig`: four strokes at different places of a 4 m cell; the water's bed and
the paths equal a restored run's, and the hashes after 30 more ticks. It fails without the change.
The shared world restored at ticks 300, 900 and 2,500 stays equal for 700 more.
