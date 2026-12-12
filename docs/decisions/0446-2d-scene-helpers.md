# 0446: 2D scene helpers are optional parts beside the tile map and the sprite

Date: 2026-12-11. Status: accepted. Package TWO-4.

## Context

A scrolling 2D game needs layers that move slower than the camera, levels made in a map
editor, water and edges that draw themselves, and rays that stop at a wall. TWO-1 and TWO-2
left all four to scripts or to hand-written scenes.

## Decision

- **`Parallax { factor }`** (core, `sprite.rs`) is presentation only, like `SpriteFlip`: the
  renderer moves the picture by `factor * camera position` on x and y; nothing in a tick
  reads it. `{0, 0}` is no change, `{1, 1}` pins the picture to the screen. A sprite gets the
  move in its matrix at extraction; a tile map's batches get it through a new
  `SpriteBatch.offset` that the sprite pass adds to vertices and culling bounds, so the
  built vertices stay shared `Arc`s and a moving camera rebuilds nothing. The hash does not
  see it: removing every `Parallax` before or after a run gives the same state hash (test
  `parallax_changes_nothing_a_tick_computes`).
- **`TileRules` is a separate optional component** on the map entity, not new fields of
  `TileMap` (new fields would change the saved text and hash of every map). It holds
  `animations` (a palette symbol cycles a list of tiles, one step per `ticks` ticks of game
  time) and `edges` (a symbol picks one of 16 tiles by which of its north, east, south and
  west neighbours join it; `joins` lists the joining symbols, empty meaning itself;
  `outside` says whether the map's border joins). Rules change only which tile is drawn:
  rows, palette and colliders stay as written. When a symbol has both, the edge rule wins.
  - An animated chunk (it holds a cell of an animated symbol) remembers the phase it was
    built at and is redrawn when the phase changes; other chunks and all colliders stay. The
    frame is a function of `game_tick`, so nothing is saved and a restore draws the same
    frame. The refresh runs in the logic stage, so a frame follows the tick that just ran.
  - A chunk of a map with edge rules hashes the ring of cells round it, so an edit on one
    side of a chunk border redraws both chunks.
  - Rules are checked with the palette when the map is built; every message names the entry.
- **Import of the open tile-editor JSON map format** (`tilemap_import`, code in
  `engine_tilemap::import`, pure and tested alone). Orthogonal, finite maps with one
  embedded tileset image and CSV tile layers. Each distinct tile (with its flips) in use
  gets a palette symbol from a fixed list, at most 93; tile properties `solid` and
  `one_way` become palette flags; tile animations become `TileRules` (durations in
  milliseconds turn into ticks at `ticks_per_second`, default 60, as the greatest common
  step); a run of layers with the same parallax becomes one `TileMap` entity, with `Parallax`
  factor `1 - parallax` when it is not 1. Each object becomes an entity with its name,
  a `Transform` in world units and a `TileObject` (class, layer, size, properties as JSON
  text). What is not read (infinite maps, external or several tilesets, margin or spacing,
  encoded layer data, diagonal flips) is refused or noted with the editor setting that fixes
  it. The operation writes through `entity_create`, so a file and a session are edited the
  same way, and without a target it returns the entities.
- **Script queries see solid tiles** (decision 0449).

## Focuses

- Modularity: all four parts sit in the tile map crate or beside the sprite components;
  the renderer learns only an offset on a batch.
- Tokens: a rule table and an import are a few lines of JSON; the import answers under 2 KB.
- Performance: a map without rules pays one extra empty-option check per cell build; a
  still map with rules costs a rule check and a phase hash per tick.
- Graphics: layers keep their sort order; parallax moves pictures, never their layer.

## Alternatives

- Fields on `TileMap` or `Sprite`: change every saved scene's hash.
- A parallax camera or a system moving entities: simulated state, saved, hashed, and wrong
  under replay at another frame rate.
- Rebuilding every chunk of a map when a frame changes: also rebuilds nothing needed.
- Several tilesets per import: needs a palette entry with its own image.

## Consequences

- `examples/scroll-layers` shows three parallax layers at two camera positions.
- `examples/tile-ray` is built from `examples/tiled-level.map.json` by `tilemap_import`.
