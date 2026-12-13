# 0436: Grid maps in 3D are text rows of models, collided as merged boxes per chunk

Date: 2026-12-13. Status: accepted. Package WLD-7.

## Context

Dungeons, rooms and block worlds are grids in 3D. Built from one entity per wall piece or
block, a 64 x 64 x 4 level is thousands of entities: slow to load, to draw and to edit, and
an agent reading the scene reads every block. Tile maps (decision 0440) solved this in 2D
with one component of text rows; 3D needs the same text with models instead of tiles,
layers stacked upward, colliders that cost little, and edits at run time that redo only
what changed.

## Decision

- **Component `GridMap { cell_size, palette, layers }`** in the tile map crate, with its
  own `GridMapModule` (same `tilemap` cargo feature, listed after `TileMapModule`), so tile
  map snapshots and scenes do not change. The text form is the tile map's: one printable
  ASCII character per cell, characters not in the palette are empty, each layer is `rows`.
  Layers go up (+Y, layer 0 at the bottom), columns along +X, rows along +Z; cell (0, 0, 0)
  has its lowest corner at the entity. Every layer has as many rows as layer 0 and every
  row is as wide; checked at load with code `gridmap.map`, the message naming layer and row.
  Edges up to 1,024 cells, up to 16 layers.
- **Palette entries `{ symbol, model, prefab, turn, solid, block, offset, scale, color }`**.
  `model` is any `Model.asset`; `prefab` a file of the scene's `PrefabSet` (read at load and
  packaged, decision 0346), whose parts with a `Model` are drawn where the file places them.
  Neither draws nothing (an invisible wall). The copy stands at the cell's centre, turned by
  `turn` exact quarter turns about +Y (no sine: turned copies line up to the bit), moved by
  `offset` in the turned frame and sized by `scale`. `color` other than white replaces the
  material as scatter items do (decision 0431).
- **A solid cell collides as its whole cell**, whatever its model looks like. That is what
  "the same level made of separate boxes" means, and it keeps collision independent of art.
- **Chunks are every layer of a 16 x 16 column block**, the unit of change tracking,
  collider building and drawing. A chunk's cells are hashed (FNV-1a); everything else of the
  map, its placement and the physics mode form a second hash; a refresh rebuilds a chunk when
  either differs, and a still map costs one change-tick check per tick.
- **Collision**: a chunk's solid cells are merged greedily in 3D (a run along +X, grown along
  +Z while whole runs fit, then up while whole rectangles fit), each box a fixed game body
  (decision 0311). Keys have bit 60 set and bits 61 to 63 clear, so they never meet tile map
  (63), terrain (62) or scatter (61) keys: scene id in bits 36 to 59 (maps with ids of 2^24
  and more get no colliders), chunk in 16 to 35, box number in 0 to 15. 2D physics gets no
  grid colliders. The 64 x 64 x 4 test dungeon has 6,394 solid cells and 297 boxes.
- **Edits**: operations `gridmap_set` (rows from x, z on one layer), `gridmap_fill` (a box of
  one character) and `gridmap_get` (paged rows, symbols, copies, draws and boxes); a file is
  edited as scene data, a live session cell by cell in place. `set_cell` and `get_cell` from
  Rust. The system runs in `Stage::Logic`, so a cell set before physics collides that tick.
- **Snapshots** keep the body keys per chunk with the hashes they were built from, as tile
  maps do, so a restore removes exactly the bodies a changed chunk had.
- **"Collides exactly like separate boxes"** is checked on what stops, rests and is hit: in
  `crates/engine-tilemap/tests/grid.rs` balls resting on a floor, a corner of four cells, a
  step, its edge, a wall top and a pillar, one falling through a gap and one rolled across
  seven cell borders into a wall end within 0.1 mm of the same balls on one box entity per
  cell, and 156 rays hit at the same distances. A fast ball that rolls across seams and then
  bounces off a wall can end centimetres apart: separate boxes have inner edges at the seams
  that a ball can catch on, merged boxes do not. That difference is a flaw of separate boxes,
  not a goal, so it is left out of the comparison.

## Focuses

- Modularity: a second module in an existing crate behind its feature; core gains one
  getter on `PrefabCache`.
- Tokens: a 64 x 64 x 4 level is about 17 KB of text in one entity; reads are paged under
  2 KB; an edit names only its cells.
- Performance: `engine_budgets` `gridmap_budgets` (decision 0437 gives the numbers).
- Graphics: copies go through the bulk draw path with per-copy culling and levels of detail.

## Alternatives

- One entity per cell or per merged box: what the package removes.
- A compound or trimesh collider per chunk: one body, but a trimesh snags at triangle edges
  and a compound needs a new physics shape; fixed boxes do not enter the solver.
- Merging across the whole map: fewer boxes, but one edit could reshape boxes far away.
- Extending `TileMap` with a third axis: a new field on an existing component changes every
  scene's hash, and sprite tiles and models share little else.
