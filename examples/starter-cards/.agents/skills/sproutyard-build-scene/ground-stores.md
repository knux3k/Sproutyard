# Amounts in the ground: ground stores

Ore under a field, water in the soil, snow depth: put `GroundStores` on the entity that has
`Terrain` or `TerrainTiles` (decisions 0579, 0580). Each store is a grid of whole numbers per
ground cell that streams, saves and hashes with the tiles. What an amount means is the
game's.

- Define with `terrain_store_edit` and `define`: [{`name`, `unit`, `cell_mm` (default 8000,
  a whole multiple of the terrain's cell that divides a tile's side), `cap` (default 65535;
  above that a cell takes 4 bytes, not 2), `spread` (0-256), `cm3_per_unit`, `thresholds`,
  `start`}]. Up to eight stores; a store of the same name is replaced.
- `start` fills a tile when it is first made: `amount` (times noise `noise`, `seed`,
  `wavelength_m`, `octaves` when `wavelength_m` > 0), kept where the ground's source height
  is within `low_m`-`high_m` (when `high_m` > `low_m`), its slope at most `max_slope_deg`,
  and layer `layer` (1-4) weighs at least `min_weight`.
- Change with `edits` in the same call: `give`, `take`, `move` (to store `to`, same
  `cell_mm`), `soak` (fluid `kind`, default water, into the store) and `spring` (back out),
  `amount` units per cell of a circle (`x`, `z`, `radius` m; 0: the one cell). Each returns
  what really moved: never more than a cell holds or has room for.
- Fluids: `cm3_per_unit` says how much fluid one unit is (1000: litres); soak and spring
  need a `FluidField` over the place, and the fluid and store ledgers always sum to the start.
- `spread` evens a store toward its neighbours: each pass moves `spread`/512 of a
  difference, one sixteenth of the rows a tick, across loaded tiles (not across round-world
  faces).
- Read with `terrain_store_read` (`store`, `x`, `z`, `columns` x `rows` up to 32 x 32,
  `cell_m`) and `terrain_store_info` (ledgers: started, given, taken, total; bytes).
- Scripts: `engine.groundStore(store, x, z)` and `engine.groundStoreEdit({mode, store, x,
  z, radius, amount, to, kind})`. Rust and other modules: the core ground store seam.
- Events: `ground_store_crossed` (`store`, `x`, `z`, `threshold`, `up`) when a cell crosses
  one of its store's thresholds, 32 a tick at most; terrain_error for a bad store.
- State: `GroundStores.tiles` (made tiles, strings of what differs from the start) and
  `ledgers` are written by the module; never write them by hand. A save writes each changed
  tile as its own part.
- Drawing a store is the game's: a game shader can read it as a data image.
