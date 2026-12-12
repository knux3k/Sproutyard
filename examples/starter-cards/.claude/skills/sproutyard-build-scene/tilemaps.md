# Grid levels: tile maps

A maze, a dungeon floor or a 2D platform level is one entity with a `TileMap`, not one
sprite per wall (decision 0440). The level is text: one ASCII character per cell.

- Fields: `tileset` (an image cut into `tile_size` pixel tiles, numbered left to right then
  down from 0), `cell_size` in world units, `color`, `depth` (collider thickness in 3D; 0 =
  one cell), `palette` (each entry: `symbol`, `tile`, `solid`, `one_way`, `flip_x`,
  `flip_y`) and `layers` (each: `rows` of text, top row first, and a draw `layer` as for
  `Sprite`). Characters not in the palette are empty: use `.` or space.
- Placement: cell (0, 0) is the top-left corner at the entity's `Transform`; columns go
  along +X, rows along -Y. For a floor in 3D, turn the entity -90 degrees about X.
- Create it with `entity_create` (all fields; `project_schema` with `{"types": ["TileMap"]}`).
- Edit with `tilemap_set` (rows written from `x`, `y`) and `tilemap_fill` (a rectangle of one
  character). On a `session` only the touched 32 x 32 chunks are rebuilt.
- Read with `tilemap_get`: size, palette symbols, then a page of rows (`y`, `count`, `x`,
  `width`; `next_y` for more). On a live world it also gives `chunks` drawn and `boxes`.
- Solid cells collide in 2D and 3D physics as merged fixed boxes (no entity each). Cells
  with `solid` and `one_way` are jump-through ledges (passed from below, landed on from
  above); a character with `OneWayDrop` drops through them.
- Scripts: `engine.tile(map, x, y, layer?)` returns the character ("" outside);
  `engine.setTile(map, x, y, "#", layer?)` changes a cell, colliding from this tick.
- Errors: `tilemap.map` (rows of different widths, a bad palette symbol), `tilemap.tileset`
  (unreadable image, a tile past the last one). At run time a broken map is not drawn and an
  event of kind tilemap_error says why.
