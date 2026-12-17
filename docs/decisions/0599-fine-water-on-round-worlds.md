# 0599: Fine water on round worlds

Date: 2026-12-17. Status: accepted. Package PHY-18 (decision 0335). Focuses 1 (modularity),
3 (performance).

## Context

A round `FluidField` (PHY-15, decision 0607) is the face strip: six faces of `n` by `n`
coarse cells side by side, joined through the core edge table. Fine tiles (PHY-9, decision
0481) were refused on it, so splashes, pouring and small streams at hand scale could not
happen on a planet. Gases were refused with the same message.

## Options

1. A fine field per face, joined at the edges: six maps of tiles and their own seams, and
   every place that names a tile changed.
2. Tiles on the strip as the coarse cells are, joined across a face edge at their borders:
   a face is a whole number of tiles, so a tile never crosses an edge and only a tile's
   halo looks across.
3. Tiles on the sphere's own grid: a third layout beside the strip and the cube map.

## Decision

Option 2.

- **Layout.** A tile key is a column and row of the tile strip, as on a flat field. A face
  of `n` coarse cells is `n / k` tiles (the flat rule that the field's cells divide by a
  tile's `k` cells already makes it whole), so a tile lies on one face and reads its
  ground from the seam as one face read.
- **Tile neighbours** come from an edge table over the tile strip; a tile's halo cells from
  an edge table over the fine strip (`n * ratio` cells a face side). Across an edge the
  neighbour's four directions are turned into the tile's own with a table made once per
  face side from two cells along it (the quarter turn the coarse cells take implicitly).
  The halo copies ground, layers and flows with that turn; a refusal in a halo stops the
  neighbour's pipe through its side that looks back. A side maps onto its neighbour in a
  line, so it is worked out once per side and step, not per cell; a side inside a face
  takes the flat path.
- **Corners.** The carry rule is the coarse one (0607): the fine edge table steps from a
  corner cell to one cell of each neighbouring face, so each of a corner tile's two sides
  meets one tile and the three tiles at a cube corner share no fourth.
- **Seams with coarse cells.** The coarse step's flows into and out of owned cells, and the
  stopping of faces between two owned cells, ask the coarse grid's own neighbour (round
  aware) and read the neighbour's pipe through its side that looks back. Opening, closing
  and the ledger are unchanged: they work per coarse cell.
- **Focus.** A focus is a world point. On a round world it is projected onto every face it
  is in front of, and tiles open within the radius of that point on each, so a hand at an
  edge opens tiles on both faces (and three at a corner). A region read or edit (a circle)
  stays on the face of its centre, as for coarse cells.
- **Gases** stay refused on a round world, now with their own message.

## Cost

Nothing for a field without fine tiles, and nothing on a flat field (tables are `None`).
Measured with `round_fine`'s ignored timing test (release, four cloud cores, 41 tiles of
8 x 8 fine cells, water added every tick so every wet tile steps, the coarse field alone
subtracted): fine tiles round mid-face against the same tiles flat 0.89 to 1.23, across a
face edge against flat 0.90 to 1.07 over four runs: within the noise, under the 10%
target. The coarse field of that test planet (one chunk a face) costs about twice its flat
copy, because waking spreads to every face; that is PHY-15's coarse cost, unchanged here.

## Not done

Gases on round worlds. Drawing (WLD-20). Water over unloaded tiles (WLD-19): fine tiles over
ground the terrain has not loaded are walls, as coarse cells are.
