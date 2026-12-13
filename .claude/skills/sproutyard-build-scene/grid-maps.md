# Grid levels in 3D: grid maps

A dungeon, a set of rooms or a block world is one entity with a `GridMap`, not one entity
per wall or block (decisions 0436, 0437). Cells are text, one character each, in layers
stacked upward; the palette says what stands in a cell.

- Fields: `cell_size` (x, y per layer, z), `palette` of `{ symbol, model, prefab, turn,
  solid, block, offset, scale, color }`, `layers` of `{ rows }`, layer 0 at the bottom.
  Columns go along +X and rows along +Z from the entity's position (row 0 is the far edge
  seen from above). Every layer is the same size.
- A palette entry draws `model` (any `Model.asset`) or `prefab` (a file the scene's
  `PrefabSet` lists; its parts with a `Model` are drawn), at the cell's centre, turned by
  `turn` quarter turns about +Y, moved by `offset` and sized by `scale`. `color` other than
  white replaces the material. Neither model nor prefab: an invisible cell.
- `solid` cells collide as their whole cell, merged into few fixed boxes per 16 x 16 column
  chunk (3D physics only). `block`: the model fills its cell, so a block with blocks on all
  six sides is not drawn. Set it on cubes, not on thin pieces.
- Create it with `entity_create` (all fields; `project_schema` with
  `{"types": ["GridMap"]}`). Edit with `gridmap_set` (rows written from `x`, `z` on `layer`)
  and `gridmap_fill` (`width` x `depth` x `layers` of one character); read with
  `gridmap_get` (a page of one layer's rows, symbols, copies, draws, boxes).
- A live session is edited in place: only the touched chunk is rebuilt and the cell
  collides the same tick. Rust game code uses `engine_tilemap::grid::set_cell`.
- Errors: `gridmap.map` names the layer, row or palette entry (layers of different sizes, a
  turn above 3, a prefab not in `PrefabSet`). A map broken at run time is not drawn and an
  event of kind gridmap_error says why.
