# Roadmap: world building in 3D and 2D (WLD, TWO)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers: WLD 0425 to 0439 (no spare); TWO 0440 to 0449
(spare 0447 to 0449).

## Area rules

- Geometry built by the engine is a pure function of scene data and a seed: the same input
  gives the same vertices on every machine (`+ - * /` and `libm`).
- A level feature is data an agent can write in few tokens (text rows, a short recipe) and
  read back paged. Prefer one component that describes a thousand things over a thousand
  entities.
- New drawing goes through a hook beside `BulkDrawHooks` and `QuadDrawHooks` in
  `crates/marionette-core/src/spatial.rs`, filled by the feature's own module, so the renderer
  does not learn about game concepts.
- Generated meshes and collider data are cached with a bound and rebuilt only when their
  input changes (MEMORY-AND-CRASHES.md).
- A visual feature adds a reference image under `examples/reference/` and a stability mode
  (skill `engine-add-scene-or-mode`). Prove a feature on a new variant scene; do not edit the
  proof games under `games/`, whose hashes are pinned.

## WLD-1 Capsule, cylinder and cone meshes; a warning for box characters

- Status (WLD-1): done 2026-12-02, PR 129, level slice
- Proof (WLD-1): `cargo test -p marionette-assets -p marionette-agent --test lint_ops -p marionette-physics --test primitive_shapes`; reference `examples/reference/primitives.png` made on lavapipe (software Vulkan); suite mode `render-3d-primitives`.
- Unchecked (WLD-1): render mode on a hardware GPU; stability soak not run in the cloud.
- Tier: Sonnet. Size: S. Wave: 0.
- Needs: none.
- Decisions: 0425.
- Touches: `crates/marionette-assets/src/lib.rs` (`primitive`), a new file `lint.rs` in the
  agent crate called from `validate_one` in `crates/marionette-agent/src/project.rs`.

**Why.** Colliders can be capsules and cylinders but the built-in meshes cannot, so a
character is a stretched sphere over a capsule (gap G10). A character with a sharp box
collider drags on flat ground and nothing says so (gap G14).

**Today.** `primitive` knows cube, sphere, plane and grid. `ColliderShape` has `Capsule` and
`Cylinder`. `scene_validate` checks types and references only.

**Build.**
1. `primitive:cylinder` (radius 0.5, height 1, along Y), `primitive:cone` (same box) and
   `primitive:capsule` (radius 0.5, straight part 1, total height 2), each with normals and
   UVs. A capsule cannot be stretched by scale without bending its ends, so also accept
   `primitive:capsule:<radius>:<half_height>` matching the collider's fields.
2. `lint.rs`: cross-component checks that return warnings. First check: an entity with
   `CharacterController` and a `Cuboid` collider gets `physics.character_cuboid` with the fix
   "use `RoundCuboid` or `Capsule`". `scene_validate` and `project_validate` include
   warnings; they do not fail a valid scene. TLS-4 adds more checks to this file.

**Done when.** Unit tests pin vertex counts and bounds; an example scene with the three
shapes has a reference image and a stability mode; a `ConvexHull` collider built from each
new primitive works; the warning has a test for both the bad and the good case; the six
proof games validate without new errors; reference docs regenerated.

## WLD-2 Paths and swept meshes

- Status (WLD-2): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: none. Unlocks: PHY-1 examples (platforms on rails), ANI-7, WLD-5 (rivers).
- Decisions: 0426, 0427.
- Touches: a new crate `marionette-path` (module), agent operations.

**Why.** Roads, walls, rails, rivers and patrol routes are curves. Today a curve is many
straight boxes (48 wall segments in one proof game, gap G15).

**Build.**
1. Component `Path { points, closed, kind }` (straight, smooth through points, or with
   handles), with pure functions for position, tangent and length at a distance.
2. Operation `mesh_sweep`: sweeps a 2D outline (points and UVs) along a `Path` into a game
   mesh or a `.glb` beside the scene, with caps, banking and UVs by length; an optional
   matching `TriMesh` collider.
3. Component `OnPath { path, distance, speed, mode }` moves an entity along a path each tick
   (once, loop, back and forth). Scripts: `engine.pathAt(path, distance)`.

**Done when.** A track variant scene replaces the wall boxes with one swept mesh and passes a
drive scenario; arc-length sampling is pinned by a table test; a 2 km path with 10,000
samples meets a budget; reference image; skill text in `marionette-build-scene`.

## WLD-3 Terrain

- Status (WLD-3): open
- Tier: Opus. Size: L. Wave: 2.
- Needs: PHY-4 (height field collider), CORE-8 (noise). Unlocks: WLD-4, NAV-1 on terrain.
- Decisions: 0428, 0429, 0430.
- Touches: a new crate `marionette-terrain`, renderer hook, agent operations.

**Why.** Outdoor games need ground that is not a flat plane or a hand-made model. The porting
table lists `Terrain` as a gap.

**Today.** A game's Rust code can build a mesh and collide with it (`mesh:<name>`, decision
0180). There is no data-driven terrain, no layers, no level of detail for ground.

**Build.**
1. Component `Terrain { heights, size, height_scale, layers, splat }`: a 16-bit height image,
   up to four tiling layers (base colour, normal, roughness) and a weight image.
2. Chunked mesh with distance-based detail and no cracks, culled per chunk with the existing
   culling; shadows and all opt-in looks work on it.
3. Operations: `terrain_create` (flat, from an image or from a noise recipe), `terrain_sculpt`
   (raise, lower, smooth, flatten at a point with a radius), `terrain_paint`, and
   `terrain_sample` (height and normal at points, so an agent can place things).
4. Scripts and Rust: height at a point. Runtime sculpting rebuilds only touched chunks and
   their collider rows.

**Done when.** A 1 km terrain at 1 m cells holds the frame budget in PERFORMANCE.md on the
software renderer's scale and on hardware (unchecked until owner session OWN-1); a body
dropped anywhere rests on the surface within 1 cm; sculpting twice with the same input
gives the same bytes; reference image; stability mode with runtime sculpting; a skill.

**Not in this package.** Holes, overhangs, more than four layers, streaming of huge worlds.

## WLD-4 Scatter: many props, grass, wind

- Status (WLD-4): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-8; WLD-3 for terrain surfaces. Unlocks: outdoor looks.
- Decisions: 0431, 0432.
- Touches: a new crate (or the terrain crate), `BulkDrawHooks`.

**Build.**
1. Component `Scatter`: what to place (models or a prefab), on which surface (terrain, or
   colliders under an area), density, height and slope limits, a noise mask, minimum spacing,
   random turn and scale, and a seed. Placement is computed, not stored per copy.
2. Drawn as bulk copies in cells with level of detail and culling; grass gets a wind sway in
   the vertex stage with one `Wind` resource (direction, strength, gustiness).
3. Optional colliders for large items up to a stated cap. Operation `scatter_preview` returns
   counts per cell, not positions.

**Done when.** 100,000 copies meet a stated frame budget; the same seed gives the same
placement bytes; a reference image; turning `Wind` off gives the old image.

## WLD-5 Water

- Status (WLD-5): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: REN-9 (scene colour and depth for refraction), PHY-11 (buoyancy from fluid volumes);
  WLD-10 for simulated surfaces.
- Decisions: 0433, 0434.
- Touches: renderer (new file), core component.

**Build.** Component `Water` on a plane or a mesh: colour by depth, moving normals, sky and
probe reflections, refraction of what is below, foam where it meets geometry, and a tint and
fog when the camera is under it. Buoyancy comes from PHY-11 (a `FluidVolume` box or a
simulated field); on a simulated field the shading applies to the surfaces WLD-10 builds.

**Done when.** Reference images above and below the surface; cost stated per megapixel;
a floating-crate scene passes a scenario test; absent component changes nothing.

## WLD-10 Fluid surfaces

- Status (WLD-10): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-5; PHY-9 for fine tiles. Unlocks: simulated water for WLD-5.
- Decisions: 0439.
- Touches: the `marionette-fluid` crate (a new drawing file), a new hook beside `BulkDrawHooks`
  in `crates/marionette-core/src/spatial.rs`, a new renderer file.

**Build.** Drawing for fluid fields (decision 0719): a surface mesh per chunk from the column
tops, coarser with distance and culled per chunk; fine tiles drawn instead of the coarse
cells beneath, with skirts so the seam shows no gap; colour and alpha from the top layer's
type, tinted by dissolved amounts; a flow attribute for moving normals; heights eased
between ticks (presentation only). Only chunks that changed upload vertices. Splashes are
drawn effects with no volume.

**Done when.** Reference images of a lake, oil on water and a flood front; GPU cost per
megapixel and upload bytes per tick recorded; a dry field draws nothing; a scene without a
field draws exactly as before; headset cost unchecked until OWN-1.

## WLD-6 Blockout and placement operations

- Status (WLD-6): done 2026-12-02, PR 142, level slice
- Proof (WLD-6): `cargo test -p marionette-agent --test blockout --lib blockout` (file, live session, ramp surface by raycast, 200 entities in 15 calls, answers under 2 KB); cloud machine.
- Unchecked (WLD-6): glTF models count as points in `scene_measure` and `Ground`; no render check of a blockout level.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: WLD-1.
- Decisions: 0435.
- Touches: a new file in the agent crate beside `crates/marionette-agent/src/edit.rs`; one line
  per operation in `crates/marionette-agent/src/lib.rs`.

**Why.** An agent builds a level one `entity_create` at a time and cannot see where things
are without a screenshot. A few compound operations cut the calls and the tokens (focus 2).

**Build.** Operations built on the existing edit code, each with a `dry_run`:
- `blockout_add`: a box, ramp, stairs, cylinder or wall with `Transform`, `Model`, `Material`
  and a fixed `Collider` in one call, sized in metres.
- `entity_array`: copies of an entity along a line, a grid or a circle.
- `entity_align`: drop to the ground below (ray), snap to a grid, or spread evenly between
  two points.
- `scene_measure`: bounds of an entity or the scene, the distance between two entities, and
  what is within a radius of a point (paged).

**Done when.** Each operation has a test on a file and on a live session; a 200-entity
blockout level is built by under 20 calls in a test recipe; outputs stay under 2 KB each for
that recipe; the skill `marionette-build-scene` names them; reference docs regenerated.

## WLD-7 Grid maps in 3D

- Status (WLD-7): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: TWO-1 (same palette and text-row format), CORE-4.
- Decisions: 0436, 0437.
- Touches: the tile map crate from TWO-1.

**Build.** Component `GridMap`: cells in layers of text rows, a palette that maps a character
to a model or prefab and a turn, drawn as bulk copies, with colliders merged into as few
boxes as possible. Operations to set and read cells. Used for dungeons, rooms and block
worlds.

**Done when.** A 64 by 64 by 4 map is one entity, draws within a stated budget, and collides
exactly like the same level made of separate boxes (scenario test); runtime cell edits
rebuild only the touched chunk.

## WLD-8 Measure models by their bounds

- Status (WLD-8): done 2026-12-03, PR 177, level slice
- Proof (WLD-8): `cargo test -p marionette-agent --test blockout` (`models_are_measured_and_rest_on_a_ramp`: a scaled, node-moved glTF measures to 0.01 m, drops onto a ramp at 0.65 m, answers under 2 KB); drift hash unchanged. Cloud Linux, 4 cores.
- Unchecked (WLD-8): a skinned model with a node transform not tested; rotated models get the box around the turned box; whole `cargo test` runs on GitHub.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: WLD-6.
- Decisions: 0438.
- Touches: `crates/marionette-agent/src/blockout.rs`.

**Why.** WLD-6 left it unchecked: `scene_measure` and the drop to the ground in
`entity_align` treat an entity with a glTF model as a point. An agent that asks how large a
model is, or sets one on the ground, gets a wrong answer for the entities it can see least
(first plan refresh, decision 0331).

**Build.** The bounds of a model entity are its meshes' bounds under its transform. Read
them from what the importer already stores; load no pixels. `scene_measure` reports them,
and the drop to the ground rests the bottom of the bounds on the surface. A skinned model
uses its rest pose, and the answer says so.

**Done when.** A model's measured box matches its known size within a millimetre; a model
dropped on a ramp rests on it without sinking in; answers stay under 2 KB; no hash moves.

## TWO-1 Tile maps

- Status (TWO-1): done 2026-12-02, PR 145, level usable
- Proof (TWO-1): `cargo test -p marionette-tilemap` (merging, 2D and 3D collision, an edit rebuilds one chunk, snapshot after edits); `--test tilemaps` in marionette-cli runs `examples/tile-keeper.test.json` (proof game 1 with one TileMap: same scripted win, 99 fewer sprites, hash and image pinned) and the operations; `engine_budgets` `tilemap_budgets` (256 x 256: load 17 ms, tick 0.24 ms, edit tick 1.1 ms); modes tile-keeper and tile-keeper-render. Cloud Linux, 4 cores, lavapipe. One-way cells collide since PR 170 (PHY-2; tilemap test `one_way_cells_are_passed_from_below_and_landed_on`).
- Unchecked (TWO-1): GPU frame time on hardware; 2D navigation and script shape queries do not see tile boxes (core queries return entities only).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: WLD-7, NAV-1 (2D grid), AI-6 templates.
- Decisions: 0440, 0441.
- Touches: a new crate `marionette-tilemap` (module), a sprite batch hook in
  `crates/marionette-core/src/spatial.rs` and its use in `crates/marionette-render/src/extract.rs`,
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
  section in `marionette-build-scene`.

**Not in this package.** Automatic edge tiles, animated tiles, isometric and hex grids,
importing outside map editors' files (TWO-4).

## TWO-2 Sprite animation and sprite basics

- Status (TWO-2): done 2026-12-06, PR 242, level usable, OWN-1 pending
- Proof (TWO-2): `cargo test -p marionette-render --test sprite_look` (flip, anchor, sort by Y, nine-slice, exact texels and atlas edges under `PixelArt`); `-p marionette-cli --test sprite_anim` (`examples/sprite-walk*.test.json`: clip ends at ticks 63 and 93, images at ticks 40 and 100, hashes; `atlas_pack`, `sprite_sheet_import`); core and agent `sprite` unit tests; `--test render` references unchanged; modes sprite-walk (long 216,000 ticks, p99 0.07 ms) and sprite-walk-render. Cloud Linux, 4 cores, lavapipe.
- Unchecked (TWO-2): hardware GPU frame time; screen UI images get nearest sampling but no pixel move; `SpriteSlice` on `UiImage` is UI-3's.
- Tier: Sonnet. Size: M. Wave: 1. Escalate the atlas packer if it needs a new dependency.
- Needs: SCR-1 merged (script files).
- Decisions: 0442, 0443.
- Touches: `crates/marionette-core/src/spatial.rs` (new components), sprite extraction and the
  sprite pass in the renderer, script prelude and typings, an agent operation.

**Why.** A 2D character today is a still image; flipping it, animating it and keeping pixel
art sharp are done by hand or not at all.

**Today.** `Sprite` and `SpriteRegion` only. The sprite sampler is always linear
(`sprite_sampler` in `crates/marionette-render/src/renderer.rs`), so pixel art is blurred.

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

- Status (TWO-3): open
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

- Status (TWO-4): open
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: TWO-1, TWO-2.
- Decisions: 0446.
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
