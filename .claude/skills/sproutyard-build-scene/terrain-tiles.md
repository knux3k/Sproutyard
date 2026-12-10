# Large worlds of ground: terrain tiles

A world of ground larger than one terrain (kilometres, up to 65,536 tiles a side) is one
entity with `TerrainTiles` (decisions 0375, 0376). Each tile is a terrain grid of its own;
only loaded tiles cost memory. Strokes, samples, scripts and the ground seam work as on a
`Terrain` (page `terrain.md`).

- Make it with `terrain_tiles_create`: `tiles` [x, z], `tile_cells` (a multiple of 64,
  default 256) of `cell_mm` (default 1000); a tile side must be a whole multiple of 8 m.
  `step_mm`, `layers` and `noise` as for a terrain. Tile (0, 0) has its corner at `position`.
- Where heights come from: a tile file `<folder>/<x>_<z>.tile` when there is one, else the
  `noise` at world positions (neighbours meet; a huge world needs no files). `heights` (a
  greyscale PNG) is cut into tile files in `folder` (at most 4096 tiles).
- Which tiles load: `follow_cells: true` (default) loads every tile a live or arriving world
  cell overlaps; add `WorldCells` and a `StreamAnchor` (page `world-cells.md`). Tiles load
  in the tick after their cell is chosen, two a tick, before physics; give the cells a
  `lead` of a few ticks. `follow_cells: false` loads every tile (at most 64).
- Edit with `terrain_edit` (same strokes). A stroke may cross tiles; every tile it reaches
  must be loaded, else it is refused with `terrain.tile_unloaded` and nothing changes. On a
  scene file the tool loads the tiles it needs first.
- State: `TerrainTiles.loaded` (tiles loaded now) and `edited` (each edited tile's block
  strings) are written by the module; never write them by hand. A tile that unloads keeps
  its edits there and gets them back when it loads. A save writes each edited tile as its
  own part, so a save after one dig writes one tile.
- Read with `terrain_tiles_info`: loaded, edited, bodies, meshes waiting, each loaded tile's
  edit count and content hash; `terrain_sample` for heights at points.
- Events: terrain_tile_loaded and terrain_tile_unloaded (`x`, `z`), terrain_error. Readers
  of the ground seam see a tile's rectangle in the changed list when it loads or unloads;
  off loaded tiles the seam answers no ground.
- Drawing: chunk meshes at four detail levels in rings round the view, skirts between
  rings and tiles; draw meshes for new or edited chunks are built 32 a tick, colliders at
  once. Far ground past the loaded tiles is not drawn.
- Example: `examples/terrain-tiles/world.scene.json` (a rover digs while it drives).
