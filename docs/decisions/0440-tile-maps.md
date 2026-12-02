# 0440: Tile maps are one component of text rows, drawn and collided per chunk

Date: 2026-12-02. Status: accepted. Package TWO-1.

## Context

A tile game spawned one sprite entity per wall (99 in the top-down proof game, gap G1): slow
to draw, slow to edit, and an agent reading the scene read every wall. Grid levels (mazes,
dungeons, 2D platform levels) need one entity, a text form an agent can read and write a
page at a time, colliders that do not cost a body per cell, and edits at run time that
redo only what changed.

## Decision

- **New crate `marionette-tilemap` with `TileMapModule`** (cargo feature `tilemap`, on by
  default, after navigation in the standard module list). Component `TileMap { tileset,
  tile_size, cell_size, depth, color, palette, layers }`: `palette` entries are `{ symbol,
  tile, solid, one_way, flip_x, flip_y }`; each layer is `rows` of text plus a draw `layer`.
  One printable ASCII character per cell, so a cell is a byte index and a 40 x 30 level is
  about 1.3 KB. Characters not in the palette are empty. Every row of every layer is the same
  width; checked at load with code `tilemap.map` (the message names layer and row), and an
  unreadable tileset or a tile past its last one is `tilemap.tileset`.
- **The rows stay inline in the component**, not in a separate file as prefabs are: the rows
  are already the compact form, runtime edits must be scene state (saved, restored, hashed),
  and `tilemap_get` pages rows so nobody reads a big map whole. Importing other editors'
  files is TWO-4.
- **Chunks of 32 x 32 cells** are the unit of building, drawing, culling and change
  tracking. A chunk's cells are hashed (FNV-1a); the map's other fields, placement, physics
  mode and tileset size form a second hash. A refresh rebuilds a chunk when either differs.
  Whether a map changed at all is one change-tick check per map per tick, so a still map
  costs nothing.
- **Drawing** is one sprite batch per non-empty chunk through the new sprite hook (decision
  0441), built once and shared by `Arc` with every frame until the chunk changes. UVs are
  inset half a texel like `SpriteRegion`, so neighbouring tiles never bleed.
- **Collision**: solid cells of a chunk are merged greedily (a run as wide as it goes, grown
  down while the run below is solid), an exact cover in a fixed order. Each rectangle is a
  fixed physics game body (decision 0311), not an entity, so it costs no scene data and
  works in 2D and 3D physics; in 3D a box rises `depth` (0 = one cell) along the map's local
  +Z. Game body keys with bit 63 set are reserved for tile maps: map scene id in bits 40 to
  62 (maps with ids of 2^23 and more get no colliders), layer, chunk, box number. Rapier's
  fixed bodies do not enter the solver, so one per box costs only broad-phase entries; a
  compound collider would need a new physics shape. Merging stops at chunk borders so an
  edit touches only its chunk's boxes.
- **One-way cells** keep their flag but get no collider until one-way colliders exist
  (PHY-2 maps the flag).
- **Edits**: operations `tilemap_set` (rows from x, y), `tilemap_fill` (a rectangle of one
  character) and `tilemap_get` (paged rows, palette symbols, chunk and box counts). A file is
  edited as scene data; a live session is edited cell by cell in place (no reload). Scripts
  get `engine.tile` and `engine.setTile` through a `TileAccess` resource the module offers
  (the `RayCaster` pattern), so the script crate does not depend on the module. The module's
  system runs in `Stage::Logic`, after scripts and before physics: a cell set by a script
  collides in the same tick.
- **Snapshots**: the component holds the cells; physics holds the bodies; the module saves
  the body keys per chunk with the hashes they were built from, so after a restore the next
  refresh removes exactly the bodies a changed chunk had.
- A map whose fields break at run time (a script writes a short row) is not drawn and has no
  colliders, and a `tilemap_error` event says why; the tick goes on.

## Focuses

- Modularity: a module behind a feature; core gains only a resource type and a hook type.
- Tokens: a level is text; reads are paged and under 2 KB.
- Performance: `engine_budgets` `tilemap_budgets`, 256 x 256 cells, 300 balls, 2D, 4 cloud
  cores: load and build 17 ms, a tick 0.24 ms, a tick that sets one cell by script 1.1 ms,
  frame extraction 0.03 ms.
- Graphics: tiles go through the sprite pass, so they blend and sort with sprites.

## Alternatives

- One entity per cell, or per merged box: what the package removes.
- A trimesh collider from a game mesh: 3D only, and thin triangles snag characters.
- Merging across the whole map: fewer boxes, but one edit could reshape boxes far away.
- A map file named by the component: runtime edits would need a second store to be saved.

## Consequences

- The top-down proof game's maze is one entity in `examples/tile-keeper.scene.json`: the
  same scripted win with 99 fewer sprite entities.
- Automatic edge tiles, animated tiles, isometric and hex grids are later packages.
