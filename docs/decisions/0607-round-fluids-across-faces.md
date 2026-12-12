# 0607: Round worlds: one edge table in core, fluid fields over the face strip

Date: 2026-12-11. Status: accepted. Package PHY-15.

## Context

On a round world (WLD-15, decision 0605) a fluid field was a flat rectangle that ended at its
edges. PHY-15 asked for one edge table in core that every grid module asks, and for fluids
whose flow, sleep and exact ledger hold across a face edge and at a cube corner, down toward
the centre, with no cost to a flat world.

## Decision

- **The edge table is `engine_core::round::EdgeTable`**: for each face and each of its four
  sides, the face beyond, the cell beyond as a line along the side, and the direction there
  that looks back. It is built once per grid size from `across_cell` (exact integers) and
  then is a lookup. It is a plain value a module builds for its own grid size rather than a
  resource: fluid and weather grids have their own cell counts, and a resource would only
  hold the same pure function.
- **One `FluidField` over the face strip, not one per face.** The package text said a field
  per face; the face strip (six faces of `n` by `n` cells side by side along X) is how
  WLD-15 already lays out terrain tiles and world cells. A round field sits on the entity
  that has `RoundWorld`, at the origin, with `cells.x = 6 * cells.z` and a face side within
  2% of a quarter great circle. Cell order, chunks and the saved strings are the flat
  field's, so saves, snapshots, the hash, `sample`, edits and the ledger need nothing new.
  Flat fields keep their bytes and hashes.
- **Joining**: `Grid::round` holds the table and, per chunk, the chunks across a face edge.
  A neighbour lookup returns the cell and the face of the neighbour that looks back; on a
  flat grid that is the opposite face as before (one test of `round`, measured below). A
  step reads a neighbour's flow through the face that looks back, so where two faces meet
  with a quarter turn the pipe between them is still one integer leaving one cell and
  entering the other. Waking spreads through the chunk links as through strip neighbours,
  so a chunk on the far side of an edge is stepped when water arrives.
- **Corners**: a cube corner cell has its two off-face neighbours on two different faces,
  each through its own side's link. Nothing is carried diagonally, as nowhere else in the
  grid; three faces meet and each pair trades through its own shared side.
- **Heights are above the sphere** (down is toward the centre). Cells take the nominal area
  `(side / n)^2`; the equal-angle map makes real cells up to 1.41 times larger at a corner,
  so a volume is exact by the ledger but a level is the nominal one.
- **Positions**: sources and sinks are carried from their 3D place onto the strip
  (`Sphere::locate`); a circle stays on its centre's face. Reads and edits take strip
  metres, or a face and metres on it (`fluid_read` and `fluid_edit` with `face`).
- **Work split for wide fields**: a step ran on the job pool one band of 32 rows per job, so
  a strip one face tall (4 bands) used one core per band and the slowest band set the tick
  (2.5 times the flat field at first). A field with fewer than 8 bands now cuts each band at
  chunk edges into about 16 pieces; a cell's result never depends on its piece, so hashes
  are unchanged, and a field with 8 bands or more is cut as before.
- **Cost measured** (`fluid_round_budgets`, 4 cloud cores): a 630 by 105 strip on a round
  world against the same strip as a flat field, first 120 ticks: 4.06 ms to 3.96 (2%). The
  instructions a moving cell are the same; later the round field costs more (about 4.2 to
  5.6 ms against 6) because its water keeps running round the faces where the flat strip's
  stops at its walls.
- **Not on a round field yet**: fine tiles, gases, surfaces drawn (the meshes lie in X and
  Z), floating bodies, blocks, wind on water. A field with `FluidFine` or `FluidAir` is
  refused with `fluid.field`; the rest are skipped.

## Focuses

Modularity: the table is core, each grid asks it, nothing else knows the cube. Context: no
new operations, one optional `face` field. Performance: a flat world pays one predictable
branch per neighbour lookup; a round world's inner cells step as a flat grid's, and only
cells on a face's edge read the table (measured above). Graphics: round surfaces are not drawn in this package.
