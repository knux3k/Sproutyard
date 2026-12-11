# 0375: Terrain tiles: one grid per tile, loaded by world cells in the fixed step, the loaded set in state

Date: 2026-12-10. Status: accepted (package WLD-9). Focuses 1 (modularity), 3 (performance),
4 (graphics).

## Context

WLD-3's terrain is one grid of at most 4097 by 4097 vertices in memory. A world of 64 km
cannot keep every cell, and WLD-11 already decides, in the fixed step, which world cells are
loaded around simulation anchors. Fluids line their coarse 8 m grid up with the ground and
read it through the core ground seam (decisions 0430, 0719).

## Options

1. One large grid with pages swapped in and out: every reader and edit learns about pages.
2. Tiles loaded by their own anchors and radius: a second streaming rule beside WLD-11's,
   with its own hysteresis and its own determinism to prove.
3. Tiles loaded with the world cells: a tile is loaded while a live or arriving cell
   overlaps it, asked through a new `CellAccess::loaded` function, so terrain still does
   not depend on the cells crate.

## Decision

Option 3, with each tile its own `Grid` (WLD-3's integer grid, strokes, codec, meshes and
colliders unchanged).

- `TerrainTiles { folder, tiles_x, tiles_z, tile_cells, cell_mm, step_mm, noise, layers,
  follow_cells, loaded, edited }`. `tile_cells` is a multiple of the 64-cell chunk and a
  tile side a multiple of 8 m. The package text's `height_step_mm` is `step_mm`, as on
  `Terrain`.
- A tile without a file is made from the noise at world vertex positions, so neighbours
  meet without files; a 64 km world needs none on disk. Tile files `<x>_<z>.tile` are
  `SYTILE`, a format version, the side, then heights and weights, little-endian.
- Tiles load in the terrain system in `Stage::Logic`, from the cells chosen at the end of
  the last tick, before physics. Tiles are built on the job pool in any order and added in
  (x, z) order, so the thread count never changes the result.
- `loaded` is written into the component: a restored world loads at `init` exactly the
  tiles it had, and physics then puts its bodies back, as for one terrain. Without
  `follow_cells` all tiles load (at most 64).
- A stroke copies a window of vertices (plus one of margin for smoothing) out of the tiles
  it covers, runs WLD-3's stroke on it and writes changes back into every tile holding the
  vertex, so shared borders stay equal. A stroke reaching an unloaded tile is refused
  (`terrain.tile_unloaded`) before anything changes.
- Colliders of touched chunks are rebuilt in the tick; draw meshes at most 32 chunks a tick
  from a queue (a waiting chunk keeps its old meshes).

## Consequences

- Loaded tiles and memory are bounded by the anchors (at most 1024 tiles at once).
- A tile loads one tick after its cell is chosen; cells' entities go live in the tick
  before, and the first physics step that sees them has the ground.
- Draw meshes are built inside the tick on the job pool, under the cap, not on a render
  thread; a far view past the loaded tiles is WLD-13's.
