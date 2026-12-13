# Roadmap: 2D (TWO)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Moved out of [world.md](world.md) on 2026-12-06, unchanged, when that
page reached the size limit (decision 0333). Decision numbers: TWO 0440 to 0449 (spare
0449; 0447 and 0448 are lent to world packages).

## Area rules

- Geometry built by the engine is a pure function of scene data and a seed: the same input
  gives the same vertices on every machine (`+ - * /` and `libm`).
- A level feature is data an agent can write in few tokens (text rows, a short recipe) and
  read back paged. Prefer one component that describes a thousand things over a thousand
  entities.
- New drawing goes through a hook beside `BulkDrawHooks` and `QuadDrawHooks` in
  `crates/engine-core/src/spatial.rs`, filled by the feature's own module, so the renderer
  does not learn about game concepts.
- Generated meshes and collider data are cached with a bound and rebuilt only when their
  input changes (MEMORY-AND-CRASHES.md).
- A visual feature adds a reference image under `examples/reference/` and a stability mode
  (skill `engine-add-scene-or-mode`). Prove a feature on a new variant scene; do not edit the
  proof games under `games/`, whose hashes are pinned.

## TWO-1 Tile maps

- Status (TWO-1): done 2026-12-02, PR 145, level usable
- Proof (TWO-1): `cargo test -p engine-tilemap` (merging, 2D and 3D collision, an edit rebuilds one chunk, snapshot after edits); `--test tilemaps` in engine-cli runs `examples/tile-keeper.test.json` (proof game 1 with one TileMap: same scripted win, 99 fewer sprites, hash and image pinned) and the operations; `engine_budgets` `tilemap_budgets` (256 x 256: load 17 ms, tick 0.24 ms, edit tick 1.1 ms); modes tile-keeper and tile-keeper-render. Cloud Linux, 4 cores, lavapipe. One-way cells collide since PR 170 (PHY-2; tilemap test `one_way_cells_are_passed_from_below_and_landed_on`).
- Unchecked (TWO-1): 2D navigation does not see tile boxes. Script queries do since TWO-4.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: WLD-7, NAV-1 (2D grid), AI-6 templates.
- Decisions: 0440, 0441.
- Touches: a new crate `engine-tilemap` (module), a sprite batch hook in
  `crates/engine-core/src/spatial.rs` and its use in `crates/engine-render/src/extract.rs`,
  agent operations.

**Why.** A tile game spawns one sprite entity per wall today (about 100 in one proof game,
gap G1): slow to draw, slow to edit and expensive to read.

**Build.**
1. Component `TileMap { tileset, tile_size, cell_size, palette, layers }`: `tileset` is an
   image cut into a grid; `palette` maps one character to a tile index plus flags (solid,
   one-way, flip); each layer is rows of text plus a draw `layer`. One character per cell
   keeps a 40 by 30 level near 1.3 KB.
2. Drawing: one batch per layer chunk through the new sprite hook; only chunks on screen.
3. Collision: solid cells merge into as few rectangles as possible on one fixed body, built
   by the module (works in 2D and 3D physics modes).
4. Operations `tilemap_set` (a rectangle of rows), `tilemap_fill`, `tilemap_get` (paged
   rows). Scripts: `engine.tile(map, x, y)` and `engine.setTile(map, x, y, char)`; a runtime
   edit rebuilds only the touched chunk and its colliders.

**Done when.**
- A variant of the top-down proof game uses one `TileMap` for its walls and passes the same
  scripted win; its entity count falls by the number of walls.
- A 256 by 256 map draws and collides within a stated budget; a budget test covers a cell
  edit.
- Save and restore keep runtime edits; reference image; stability mode; a new skill or a
  section in `sproutyard-build-scene`.

**Not in this package.** Automatic edge tiles, animated tiles, isometric and hex grids,
importing outside map editors' files (TWO-4).

## TWO-2 Sprite animation and sprite basics

- Status (TWO-2): done 2026-12-06, PR 242, level usable, OWN-1 pending
- Proof (TWO-2): `cargo test -p engine-render --test sprite_look` (flip, anchor, sort by Y, nine-slice, exact texels and atlas edges under `PixelArt`); `-p engine-cli --test sprite_anim` (`examples/sprite-walk*.test.json`: clip ends at ticks 63 and 93, images at ticks 40 and 100, hashes; `atlas_pack`, `sprite_sheet_import`); core and agent `sprite` unit tests; `--test render` references unchanged; modes sprite-walk (long 216,000 ticks, p99 0.07 ms) and sprite-walk-render. Cloud Linux, 4 cores, lavapipe.
- Unchecked (TWO-2): hardware GPU frame time; screen UI images get nearest sampling but no pixel move; `SpriteSlice` on `UiImage` is UI-3's.
- Tier: Sonnet. Size: M. Wave: 1. Escalate the atlas packer if it needs a new dependency.
- Needs: SCR-1 merged (script files).
- Decisions: 0442, 0443.
- Touches: `crates/engine-core/src/spatial.rs` (new components), sprite extraction and the
  sprite pass in the renderer, script prelude and typings, an agent operation.

**Why.** A 2D character today is a still image; flipping it, animating it and keeping pixel
art sharp are done by hand or not at all.

**Today.** `Sprite` and `SpriteRegion` only. The sprite sampler is always linear
(`sprite_sampler` in `crates/engine-render/src/renderer.rs`), so pixel art is blurred.

**Build.** All as new optional components; `Sprite` itself does not change.
1. `SpriteAnim { frames, clips, clip, start_tick, speed, looping }`: frames are regions with a
   length in ticks; a system writes `SpriteRegion` from game time; `sprite_anim_done` event.
   Scripts: `entity.playSprite(clip, options)`.
2. `SpriteFlip { x, y }`, `SpriteAnchor { x, y }` (pivot, 0 to 1), `SpriteSort { by_y }` (sort
   by Y inside a layer for top-down games), `SpriteSlice { left, right, top, bottom }`
   (nine-slice scaling; UI-3 reuses it for `UiImage`).
3. Resource `PixelArt { on }`: nearest sampling for sprites and UI images and positions
   snapped to whole pixels at draw.
4. Operation `atlas_pack`: PNG files in, one atlas PNG and a regions file out, plus
   `SpriteFrame { atlas, name }` to use a region by name. Read the common sprite-sheet JSON
   export (frame rectangles and durations) into `SpriteAnim`.

**Done when.** A walking character example has a reference image at two ticks and a scenario
test on clip ends; flip, anchor, sort and slice each have a pixel test; `PixelArt` gives
exact texels at integer scale; existing sprite reference images are unchanged; skills and
reference docs updated.

## TWO-3 Lights and shadows in 2D

- Status (TWO-3): done 2026-12-13, PR 425, level usable, OWN-1 pending
- Proof (TWO-3): `cargo test -p engine-render --test light2d` (no `Darkness2d`: same pixels; ambient, falloff, wall shadow, edge light, plain top layers, normal map); `-p engine-cli --test lights_2d` (`examples/lantern-2d*.test.json`: images with and without shadows, hashes; lights change no state hash; tile walls reach the frame as edges); `engine_budgets` `lights_2d_budgets` (64 shadowed lights: 0.26 ms CPU a frame, budget 1); `--test render` references unchanged; modes lantern-2d, -open, -render, -many-render (frame p99 21 ms on lavapipe). Cloud Linux, 4 cores, lavapipe.
- Unchecked (TWO-3): hardware GPU frame time of 64 lights; Windows shader start-up; normal maps of flipped or turned sprites and of tile maps.
- Tier: Opus. Size: M. Wave: 2.
- Needs: TWO-1 (tile occluders).
- Decisions: 0444, 0445.
- Touches: renderer sprite pass (new file), core components.

**Build.** Opt-in `Light2d` (colour, radius, falloff) and a `Darkness2d` resource (ambient
level); lights add over the darkened sprite layer; shadows from solid tiles and from
`Occluder2d` outlines; optional normal maps on sprites.

**Done when.** A lantern scene has reference images with and without shadows; 64 lights meet
a stated budget; scenes without the resource are unchanged.

## TWO-4 2D scene helpers

- Status (TWO-4): done 2026-12-11, PR 397, level usable
- Proof (TWO-4): `cargo test -p engine-tilemap` (`--test rules`: animation redraws only animated chunks, an edit by a chunk border redraws the neighbour, parallax offsets shared batches, bad rules named); `-p engine-cli --test scene_helpers` (`examples/scroll-layers*.test.json`: three layers at two cameras, one hash, images; parallax removed before or after a run gives the same hash; `tilemap_import` into a file and a session; `examples/tile-ray.test.json`: ray, sweep, raycastAll and overlap name map 1, cell 8, 3); modes scroll-layers, scroll-layers-render, tile-ray. Cloud Linux, 4 cores, lavapipe.
- Unchecked (TWO-4): hardware GPU frame time; hex, isometric, infinite and multi-tileset imports; overlap names maps, not cells; navigation still ignores tiles.
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: TWO-1, TWO-2.
- Decisions: 0446, 0449.
- Touches: the tile map crate, core components, extraction.

**Build.**
1. `Parallax { factor }`: a sprite or tile layer follows the camera by a factor at draw time
   (no script per tick, nothing in the state hash).
2. Import of the common open tile-editor JSON map format into `TileMap` layers and entities
   (`tilemap_import`), including object layers as named entities.
3. Tile animation (a palette entry cycles tiles by game time) and automatic edge tiles from
   a rule table.
4. Script rays and shape queries see solid tiles and name the map and cell they hit. TWO-1
   left this out: the core queries answer with entities only (decision 0332).

**Done when.** A scrolling scene shows three parallax layers in a reference image at two
camera positions with identical state hashes to the same scene without parallax; a sample
map file imports to a level that passes a scenario test; a script ray stops at a solid
tile in a pinned scenario.
