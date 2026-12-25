# Outdoor ground: terrain

Hills, valleys and ground a game digs or paints are one entity with a `Terrain` (decision
0428), not a model. Needs the `terrain` feature (on in the CLI and Studio; a game adds it).

- Make it with `terrain_create`: `columns` x `rows` cells of `cell_mm` (default 1000),
  heights in steps of `step_mm` (default 10) from a greyscale PNG (`heights`, 16-bit keeps
  every step), a `noise` recipe (`wavelength_m`, `amplitude_m`, `seed`, `octaves`), both, or
  flat. Up to four `layers` (`texture`, `color`, `roughness`, `tiling_m`, `numbers`) blended
  by a weight image (`splat`, RGBA = layers 0 to 3). Its corner is at `position`; a terrain is
  never turned or scaled. Up to 4096 x 4096 cells; bigger worlds: page `terrain-tiles.md`.
- Edit with `terrain_edit` strokes, applied in order: `raise` and `lower` (`amount` steps at
  the centre, falling off to `radius`), `smooth` (0-100 %), `flatten` (toward `height` steps
  by up to `amount`), `paint` (`layer`, 1-255). Same strokes, same bytes on every machine.
  Edits are scene state: stored in `Terrain.edits` (one string per edited block; never write
  it by hand), saved, hashed. On a `session` only the touched 64 x 64 chunks are rebuilt.
- Read with `terrain_sample`: size, chunks, edited blocks, height range, and for up to 64
  `points` ([[x, z]]) the height, normal and weights. Place props at the height it gives.
- Physics: one fixed height field body per chunk (needs `PhysicsSettings`); bodies rest on
  the same triangles that are drawn.
- Drawing: four detail levels per chunk by distance from the camera, with skirts so no
  cracks show; culled and shadowed like models. Layer normal maps are not drawn yet.
- Scripts: `engine.groundHeight(x, z)` (NaN off the ground) and `engine.groundEdit({ mode,
  x, z, radius, amount, layer?, height? })`. Rust: `engine_terrain::edit`, `height_at`.
- Other modules read the ground through `engine_core::ground::GroundAccess` (whole mm).
  Game code that reads changes holds a number and asks `GroundChanges::since` each tick, so a
  dig made later in the tick is not missed (decision 0877).
- Errors: `terrain.terrain` (a field out of range), `terrain.image` (unreadable heights or
  splat), `terrain.edits` (a bad edit string). At run time an event of kind terrain_error.
- Grass, stones and props on it: page `scatter.md`.
