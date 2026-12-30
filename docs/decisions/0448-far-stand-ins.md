# 0448: Far stand-ins for distant world cells

Date: 2026-12-13. Status: accepted. Package WLD-13 (world cells: decisions 0377, 0378; tiled
ground: 0375, 0376). Focuses 1 (modularity), 3 (performance), 4 (graphics).

## Context

A world of cells (WLD-11) draws only the cells near its anchors, so the world ends a few
kilometres out. Games with large simulated worlds need the far side on screen (mountains,
towns on the horizon, a map seen from high up) without loading it, and without the
simulation ever reading it.

## Decision

- **Baked, per level.** `world_cells_far` (and `world_cells_bake` with `far: true`) writes
  one merged mesh per non-empty cell, per group of 4 by 4 cells and per group of 16 by 16
  cells into `<cells folder>/far/<level>_<x>_<z>.far`, with `index.json` listing them. A
  file is the engine's own versioned little-endian format: the ground points, then the mesh.
  The bake holds one 16 by 16 group at a time, so any world size bakes in bounded memory.
- **What a stand-in holds.** Every drawn model reduced to boxes: a built-in shape to its
  own box or eight-sided shape, a model file to one box per part, coloured by `Material`,
  `Tint` and the part's colour times its texture's mean. Groups drop pieces smaller than a
  256th of their side and keep at most 2,048, largest first. Ground is a 16 by 16 grid of
  heights per stand-in, read from the tiled terrain's own files, recipe or noise with its
  edits (`FarGround`), a group taking every 4th or 16th point of its cells' grids, with a
  skirt that hides cracks against nearer ground. Game meshes (`mesh:`) have no stand-in.
- **Vertex colours, not a texture.** The package text asked for one small texture per
  stand-in. Far out a building covers a few pixels; per-vertex colour keeps a stand-in one
  mesh with nothing else to load, so no image is made. A texture can be added in the same
  format version later if a game needs detail it cannot get from colour.
- **Picking.** Resource `FarViews { range_m, detail, fade_ticks, loads_per_frame,
  rebuilds_per_frame }` turns it on. Each frame the 16 by 16 groups within `range_m` of the
  eye are walked: a group is drawn whole beyond `detail` times its side when it holds no
  live, arriving or rebuilt cell, else it splits, down to cells. A live cell draws no
  stand-in, so inside the loaded cells a frame is the same with and without the feature.
  The draws go through a bulk draw hook (`mesh:far/...`), so the renderer learns nothing new.
- **Reading ahead.** The same walk runs between ticks to read what the next frames draw. It
  covers every eye within an eighth of a cell of the camera (near its split distance a group
  is read both whole and split), so a moving camera walks again only after that far, or when
  cells, settings or rebuilt stand-ins change. About a quarter more stand-ins are read than
  one eye needs; what a frame draws is the same.
- **Fade.** For `fade_ticks` after a cell goes live its stand-in is drawn see-through,
  fading from 1 to 0 over the real cell; by sim ticks, so a shot is the same every run.
  Cells live when drawing starts do not fade.
- **Edits.** Presentation only, so nothing hashed changes: between ticks the stream marks a
  cell stale when it is kept changed or receives entities, and a live cell whose ground
  changed has its ground points read through the ground seam then. A stale cell's
  stand-in is rebuilt from its cell file, its kept entities and its ground, and drawn as a
  cell (its groups split). A kept cell seen for the first time or with a new length (a
  restore) is also rebuilt. At most 4,096 rebuilt cells; past that the baked one stays.
- **Off the frame.** As saves are (decision 0708): in a windowed run file reads and
  rebuilds go to one worker thread, at most the two caps a frame; headless runs and tests do
  them inline and uncapped, so a screenshot draws what it needs in its one frame. At most
  1,024 stand-ins read from files stay loaded, the least recently drawn dropped first.

## Not done

Round worlds came later (decision 0756). Ground painted while loaded
keeps its baked colour in a rebuilt stand-in. A ground edit made before a save shows in the
far stand-in only after that cell was loaded again. Stand-ins cast no shadows
(`BulkDraw.no_shadows`), so far ground lies unshadowed.
