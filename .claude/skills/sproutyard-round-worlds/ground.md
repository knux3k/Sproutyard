# Round ground: terrain and world cells on a sphere

A planet you can stand anywhere on, with terrain you can dig and a world that streams.

## Set up

1. The planet entity, its `Transform` at the origin: `RoundWorld` (`radius_m`,
   `face_cells`), a `GravityWell` of the same radius, and `TerrainTiles` on the same entity.
2. Six square faces are pushed out from a cube: 0 +X, 1 -X, 2 +Y, 3 -Y, 4 +Z, 5 -Z. Face 2
   is flat ground's layout (`s` along +X, `t` along +Z).
3. A face's side is a quarter great circle, `radius_m * 1.5708`, within 2%:
   - `TerrainTiles`: `tiles_x = 6 * tiles_z`, and `tiles_z * tile_cells * cell_mm / 1000`
     is the face side. Example: radius 81.49 m, `tiles_z` 2 of 64 cells of 1 m.
   - `WorldCells`: `face_cells * cell_m` is the face side (32 m cells, `face_cells` 4).
   Anything else is refused at load with the numbers to use.
4. `follow_cells` true with a `StreamAnchor` on the player loads tiles of every face the
   anchor reaches, across edges. An anchor's `radius + keep` stays under half a face.

## Places

- Entities are placed as anywhere else (`Transform`, `CellPosition` far out): no face on
  them. Physics, rays, sound and characters cross edges and corners with nothing to do.
- Flat grids put the faces side by side along X (the face strip): tile column `x` is on
  face `x / tiles_z`; world cell `x` is on face `x / face_cells`. `InCell`, tile files and
  save parts keep their names.
- Heights are whole steps above the sphere along the line from its centre; meshes and
  colliders are bent to the sphere when built.

## Operations

- `terrain_edit` strokes take `face`: `x` is then metres along that face. A stroke near an
  edge digs both faces; the edge takes one height on both sides.
- `terrain_sample` takes `face` for its points (heights are above the sphere).
- `terrain_tiles_info` gives `loaded_per_face`; `world_cells_info` gives `live_per_face`
  and takes `face` with `x`, `z`.
- The ground seam answers per face: a rectangle across two faces reads nothing
  (`terrain.crosses_face`); read each face. Over tiles not loaded, cells of a tile's coarse
  step (tile side / 16) or coarser get coarse heights, so a coarse sea covers the world.
  A `NavSurface` with `NavGround` reads each cell that way, so tiles streaming round the
  anchor never move a cell or restart a crowd's flow fields; `terrain_tiles_info` gives
  `coarse_tiles` (kept) and `coarse_max`. Heap follows the loaded tiles.
- Fluids: a `FluidField` on the planet entity over the strip (`cells` x = 6 * z, `edges`
  Closed, face side within 2%); water flows over edges and corners. `fluid_edit` and
  `fluid_read` take `face`. `FluidFine` works (a face is whole tiles; a focus at an edge
  opens tiles on both faces). No gases, blocks or bodies there.
  `FluidSurface` draws it bent onto the sphere, with no seam at face edges.
- Weather: `WorldWeather` (`cells` a face side, `recipe`, `seed`, `period`) on each planet;
  `weather_read` takes `world` (entity id) and `face`. A planet and a moon each carry their own;
  with `Clouds` and a `Sky` each world's layer draws from its own weather.

## Far views

`world_cells_bake` cuts a round scene by face (each entity goes to the strip cell of its
place on the sphere); with `far: true`, or `world_cells_far` after it, stand-ins bent onto
the sphere are baked for every face, ground included. Groups are made only where their side
(4 or 16 cells) divides `face_cells`, so use a multiple of 16. The planet seen whole from
far out is all stand-ins; those behind the horizon are skipped. Ground edited on a round
world keeps its baked stand-in (kept entities are rebuilt).

## Check it

- Tiles near a face edge: `terrain_tiles_info` shows tiles of both faces loaded.
- A dig on an edge: `terrain_sample` on both faces at the edge gives one height.
- A walk round the world: the character comes back to its start; its height above the
  sphere stays its standing height.
