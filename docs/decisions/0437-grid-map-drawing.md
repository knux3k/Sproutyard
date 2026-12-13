# 0437: Grid maps draw one bulk draw per chunk and part, and skip blocks boxed in

Date: 2026-12-13. Status: accepted. Package WLD-7.

## Context

A grid map (decision 0436) places a model or a prefab in thousands of cells. Drawing them
as entities is what the package removes; they need a path that costs the simulation nothing,
is culled per copy and rebuilds only what an edit touched. A block world also hides most
of its blocks inside others.

## Decision

- **A bulk draw hook** (`BulkDrawHooks`, the area rule's path) owned by `GridMapModule`.
  Each chunk keeps, built when its cells change, one `BulkDraw` per (palette entry, model
  part) that has copies in it: the asset, the material and one affine transform per copy.
  The hook copies the chunk's draws into the frame (48 bytes a copy); the renderer culls each
  copy and picks its level of detail. A hidden map entity (`Hidden`) is skipped.
- **Prefabs are expanded once per palette entry**, when the map's look changes: every entity
  of the resolved file with a `Model` becomes a part, placed through its `ChildOf` offsets
  below the root (an unparented entity by its `Transform` less the root's position), with
  its `Material`. The root's own place in the file is not used; the cell places it. Colliders,
  scripts and other components of the prefab are not used: `solid` decides collision, and a
  copy is presentation, never state.
- **Blocks boxed in are left out**: a cell of a `block` entry whose six neighbours are all
  inside the map and `block` cells cannot show, so it is not drawn. Cells on the map's outer
  faces are always drawn. Whether a chunk's border cell is boxed in depends on the next
  chunk, so drawing hashes the chunk with a ring of one cell round it: an edit on a border
  redraws the neighbour too (two chunks), an edit inside redraws one. Colliders hash the
  chunk alone. Off by default per entry, since only the author knows a model fills its cell.
- **No new renderer code**: grid copies are ordinary bulk copies, so they get shadows,
  reflections, culling, occlusion and levels of detail like every other model.

## Focuses

- Modularity: one hook function in the module; the renderer does not know grid maps.
- Tokens: nothing to read; `gridmap_get` reports copies, draws and boxes.
- Performance: `engine_budgets` `gridmap_budgets` on the 64 x 64 x 4 dungeon
  (`examples/grid-dungeon.scene.json`, 16 chunks, 6,537 copies in 128 bulk draws, 297
  boxes), release build, 4 cloud cores: load and build 32 ms, a tick with four balls 0.03 ms, a
  tick that sets one cell 0.16 ms, frame extraction 0.07 ms (budgets 100, 0.5, 1 and 0.5 ms).
- Graphics: reference image `examples/reference/grid-dungeon.png` (lavapipe): blocks,
  turned benches, cylinders sized by `scale` and a two-part lamp prefab.

## Alternatives

- One merged mesh per chunk: fewer draw calls, but a new mesh per edit, no per-copy culling
  or levels of detail, and a game mesh per chunk to manage.
- Hiding faces instead of whole blocks: needs a mesh per chunk again.
- Sharing transforms by `Arc` with the frame: `BulkDraw` owns a `Vec`; changing that is a
  renderer-wide change for a copy that costs well under a millisecond here.
