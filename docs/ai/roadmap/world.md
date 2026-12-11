# Roadmap: world building (WLD)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers: WLD 0425 to 0439 (no spare; WLD-9 to WLD-14 hold numbers lent by other
areas, decision 0333). The 2D packages (TWO) are in [two-d.md](two-d.md). WLD-15 on are in
[world-2.md](world-2.md).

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

## WLD-1 Capsule, cylinder and cone meshes; a warning for box characters

- Status (WLD-1): done 2026-12-02, PR 129, level slice
- Proof (WLD-1): `cargo test -p engine-assets -p engine-agent --test lint_ops -p engine-physics --test primitive_shapes`; reference `examples/reference/primitives.png` made on lavapipe (software Vulkan); suite mode `render-3d-primitives`.
- Unchecked (WLD-1): stability soak not run in the cloud (desktop GPU render mode: OWN-1).
- Tier: Sonnet. Size: S. Wave: 0.
- Needs: none.
- Decisions: 0425.
- Touches: `crates/engine-assets/src/lib.rs` (`primitive`), a new file `lint.rs` in the
  agent crate called from `validate_one` in `crates/engine-agent/src/project.rs`.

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

- Status (WLD-2): done 2026-12-10, PR 302, level usable
- Proof (WLD-2): `cargo test -p engine-path` (arc-length table within 0.1 mm of a million-step
  walk); `engine-cli --test path`; `path-track` drive hash 5cc9736a, idle hash 3d7987ea and
  image `path-track.png` (lavapipe); stability `path-track`. Release, 4-core container: a
  2.1 km path builds in 0.17 ms, 10,000 samples 1.05 ms, a road swept along it 0.6 ms
  (`engine_budgets path_budgets`).
- Unchecked (WLD-2): frame time on a hardware GPU (OWN-1); the long soak; the 1,000-rider tick
  budget in release (CI's perf job runs it).
- Tier: Opus. Size: M. Wave: 2.
- Needs: none. Unlocks: PHY-1 examples (platforms on rails), ANI-7, WLD-5 (rivers).
- Decisions: 0426, 0427.
- Touches: a new crate `engine-path` (module), agent operations.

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
samples meets a budget; reference image; skill text in `sproutyard-build-scene`.

## WLD-3 Terrain

- Status (WLD-3): done 2026-12-07, PR 273, level usable, OWN-1 pending
- Proof (WLD-3): crate tests `engine-terrain` (rest within 1 cm, same bytes twice, restore,
  seam in mm); `engine-cli --test terrain`; `terrain-valley` scenario hash 9689b0a4, image
  `terrain-valley.png`; stability `terrain-valley` 216,000 ticks p99 0.83 ms. Release, 4-core
  container, lavapipe: 1 km at 1 m loads in 0.11 s, still tick 0.02 ms, tick with a 4 m stroke
  (1 to 4 chunks) 0.8 ms, render CPU two eyes 1.6 ms (`terrain_budgets`).
- Unchecked (WLD-3): frame time on a hardware GPU (OWN-1); layer normal maps (open question).
- Tier: Opus. Size: L. Wave: 2.
- Needs: PHY-4 (height field collider), CORE-8 (noise). Unlocks: WLD-4, WLD-9, NAV-6,
  PHY-10.
- Decisions: 0428, 0429, 0430.
- Touches: a new crate `sproutyard-terrain`, renderer hook, agent operations.

**Why.** Outdoor games need ground that is not a flat plane or a hand-made model. The porting
table lists `Terrain` as a gap.

**Today.** A game's Rust code can build a mesh and collide with it (`mesh:<name>`, decision
0180). There is no data-driven terrain, no layers, no level of detail for ground.

**Build.**
1. Component `Terrain { heights, size, height_scale, layers, splat }`: a 16-bit height image,
   up to four tiling layers (base colour, normal, roughness) and a weight image.
2. Chunked mesh with distance-based detail and no cracks, culled per chunk with the existing
   culling; shadows and all opt-in looks work on it.
3. Operations: `terrain_create` (flat, from an image or from a noise recipe), `terrain_edit`
   (strokes in order: raise, lower, smooth, flatten, paint at a point with a radius; one
   operation instead of `terrain_sculpt` and `terrain_paint`, decision 0428), and
   `terrain_sample` (height and normal at points, so an agent can place things).
4. Scripts and Rust: height at a point. Runtime sculpting rebuilds only touched chunks and
   their collider rows.
5. Edits while a game runs are simulation state (third refresh, decision 0333). Heights
   are whole steps (16-bit, a step a whole number of millimetres), sculpt and paint add
   whole steps in the order asked, and a script or module may ask for the same edits the
   operations make. The state hash folds in a content hash per edited chunk.
6. The ground seam: a core hook resource of plain functions (the pattern is `TileAccess`
   in `crates/engine-core/src/module.rs`) that other simulation modules read without
   depending on the terrain crate: heights and layer weights of a rectangle at a chosen
   cell size, in millimetres, into the caller's array; a version per chunk and the
   rectangles changed this tick; a per-layer table of numbers the game gives, stored and
   never interpreted. PHY-10 (fluids on ground) and NAV-6 read it. Whichever of WLD-3 and
   PHY-10 lands first adds the hook; the other fills or reads it.

**Done when.** A 1 km terrain at 1 m cells holds the frame budget in PERFORMANCE.md on the
software renderer's scale and on hardware (unchecked until owner session OWN-1); a body
dropped anywhere rests on the surface within 1 cm; sculpting twice with the same input
gives the same bytes; reference image; stability mode with runtime sculpting; a skill.

**Cost.** State it with the proof: tick cost of an edit per touched chunk, and render CPU
for the 1 km terrain with both eyes of a headset view.

**Not in this package.** Holes, overhangs, more than four layers. Tiles, streaming and
worlds past one image are WLD-9.

**Open question (WLD-3).** Layer normal maps are not drawn: a game shader binds four images
and the four layer colours use them (decision 0429). Choices: game shaders bind more images
(a renderer change, its own package), pack normals into the colour images' alpha, or one
detail normal shared by all layers. Default until decided: no layer normals.

## WLD-4 Scatter: many props, grass, wind

- Status (WLD-4): done 2026-12-10, PR 346, level usable, OWN-1 pending
- Proof (WLD-4): crate tests `engine-scatter` (pinned placement bytes, spacing, limits,
  sculpt rebuilds only cells under it, colliders through a restore, view cone); `engine-cli
  --test scatter` (`scatter-meadow` hash b2bfa981 and image, preview file = session, no wind
  = still image); stability `scatter-meadow`. Release, 4-core cloud, lavapipe
  (`scatter_budgets`): 106,000 copies load 61 ms, still tick 0.03 ms, render CPU two eyes
  10.1 ms unthinned, 7.9 ms as written (budget 11.1).
- Unchecked (WLD-4): GPU frame time and 90 Hz on hardware (OWN-1).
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

- Status (WLD-5): done 2026-12-11, PR 374, level usable, OWN-1 pending, fields pending
- Proof (WLD-5): 0433, 0434; `engine-cli --test water` (refs `water-above`, `water-below`,
  crate floats, hash); `engine-render --test water` (none: plain alpha; waves repeat; fog
  under only); lavapipe 1080p +20 ms/MP; stability `render-3d-water`.
- Unchecked (WLD-5): hardware, headsets (OWN-1); fields (`FluidSurface` reads no copy); views
  share one under-water fog.
- Tier: Opus. Size: M. Wave: 2.
- Needs: REN-9 (scene colour and depth for refraction), PHY-11 (buoyancy from fluid volumes);
  WLD-10 for simulated surfaces.
- Decisions: 0433, 0434.
- Touches: renderer (new file), core component.

**Build.** Component `Water` on a plane or a mesh: colour by depth, moving normals, sky and
probe reflections, refraction of what is below, foam where it meets geometry, and a tint and
fog when the camera is under it. Buoyancy comes from PHY-11 (`FluidVolume` or a field);
on a field the shading applies to WLD-10's surfaces.

**Done when.** Reference images above and below the surface; cost stated per megapixel;
a floating-crate scene passes a scenario test; absent component changes nothing.

## WLD-10 Fluid surfaces

- Status (WLD-10): done 2026-12-09, PR 301, level usable
- Proof (WLD-10): decision 0439; component `FluidSurface`; example `fluid-surfaces` with
  reference images `fluid-surfaces-wide` and `fluid-surfaces-oil` (`cargo test -p engine-cli
  --test fluid_surfaces`); `cargo test -p engine-fluid --test draw` (no surface builds
  nothing and the state is the same, a dry field draws nothing, easing once then settled,
  levels by distance, upload peak 666 KB a tick); stability modes `fluid-surfaces` and
  `fluid-surfaces-render`; budget `fluid_surface_budgets` (0.54 ms a tick, budget 1.0).
- Unchecked (WLD-10): GPU cost per megapixel and headset cost (OWN-1); no refraction or shore
  foam (WLD-5); chunks at different levels have no skirts, so a narrow crack can show.
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-5; PHY-9 for fine tiles. Unlocks: simulated water for WLD-5.
- Decisions: 0439.
- Touches: the `sproutyard-fluid` crate (a new drawing file), a new hook beside `BulkDrawHooks`
  in `crates/engine-core/src/spatial.rs`, a new renderer file.

**Build.** Drawing for fluid fields (decision 0719): a surface mesh per chunk from the column
tops, coarser with distance and culled per chunk; fine tiles drawn instead of the coarse
cells beneath, with skirts so the seam shows no gap; colour and alpha from the top layer's
type, tinted by dissolved amounts; a flow attribute for moving normals; heights eased
between ticks (presentation only). Only chunks that changed upload vertices. Splashes are
drawn effects with no volume.

**Done when.** Reference images of a lake, oil on water and a flood front; GPU cost per
megapixel and upload bytes per tick recorded; a dry field draws nothing; a scene without a
field draws exactly as before; headset cost unchecked until OWN-1.

## PHY-14 Wind on water

- Status (PHY-14): done 2026-12-10, PR 319, level usable
- Proof (PHY-14): decision 0372 (as built); `cargo test -p engine-fluid --test wind` (closed
  basin setup 7.25 mm against the textbook 7.65 mm, with fine tiles 6.96 against 7.40;
  volume exact with oil over water in a gusty gale; still air gives the same bytes; same
  hash on 1 and 4 threads and after save and load); example and stability `fluid-wind`;
  256 x 256 windy lake 5.8-7.2 ms a step, the moving-field cost (`--release -- --ignored`).
- Unchecked (PHY-14): no ripple strength for the shader and no spray (drawing only).
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-5, PHY-7 (`Wind` in core); PHY-12 first in the fluid thread's order. Lives on this
  page because the physics page is full.
- Decisions: 0372.
- Touches: the `engine-fluid` crate (a new file), its surface drawing (WLD-10).

**Why.** A god game's storm should push its lakes: water piles up on the downwind shore,
the surface drifts, waves rise with the wind and spray leaves the crests. Today wind moves
bodies (PHY-7) and gases (PHY-12) but not liquid.

**Build.** Wind stress on each wet cell's top layer from the global `Wind` or a weather
field's per-cell wind (WLD-14): an integer push added to the face flows in the step,
growing with the wind speed squared and fading with depth and the type's viscosity, so a
steady wind tilts a lake (setup) and drives a slow surface drift that the flow attribute
already draws. A wind-driven ripple strength per chunk for the surface shader (drawing only).
Optional spray: drawn effects at crests over a wind speed, carrying no volume.

**Done when.** Volume stays exact; a steady wind across a closed basin sets up a tilt within
20% of the textbook wind setup; no wind changes nothing (every pinned hash stays); one hash
on 1 and 4 threads and after save and load; cost per tick measured; a stability mode.

## WLD-6 Blockout and placement operations

- Status (WLD-6): done 2026-12-02, PR 142, level slice
- Proof (WLD-6): `cargo test -p engine-agent --test blockout --lib blockout` (file, live session, ramp surface by raycast, 200 entities in 15 calls, answers under 2 KB); cloud machine.
- Unchecked (WLD-6): glTF models count as points in `scene_measure` and `Ground`; no render check of a blockout level.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: WLD-1.
- Decisions: 0435.
- Touches: a new file in the agent crate beside `crates/engine-agent/src/edit.rs`; one line
  per operation in `crates/engine-agent/src/lib.rs`.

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
that recipe; the skill `sproutyard-build-scene` names them; reference docs regenerated.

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
- Proof (WLD-8): `cargo test -p engine-agent --test blockout` (`models_are_measured_and_rest_on_a_ramp`: a scaled, node-moved glTF measures to 0.01 m, drops onto a ramp at 0.65 m, answers under 2 KB); drift hash unchanged. Cloud Linux, 4 cores.
- Unchecked (WLD-8): a skinned model with a node transform not tested; rotated models get the box around the turned box; whole `cargo test` runs on GitHub.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: WLD-6.
- Decisions: 0438.
- Touches: `crates/engine-agent/src/blockout.rs`.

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

## WLD-9 Terrain in tiles: streamed, dug and painted while the game runs

- Status (WLD-9): done 2026-12-10, PR 350, level usable, OWN-1 pending
- Proof (WLD-9): `engine-terrain` tests `tiles` (border strokes, restore, parts, refusal, unload bytes), release `tiles_large` (64 km, 62,500 tiles: peak 486 MiB, 64x64 edit 0.33 ms, idle tick 0.02 ms, draw hook 0.62 ms for 416 chunks); cli `terrain_tiles` (1 and 4 threads, ops, `terrain-tiles.png`); stability `terrain-tiles`; Linux cloud container, lavapipe.
- Unchecked (WLD-9): 16 km view (WLD-13); a tile load tick up to 34 ms; meshes built in the tick; Windows.
- Tier: Opus. Size: L. Wave: 2.
- Needs: WLD-3 (one terrain, its edit path and the ground seam), WLD-11 (which tiles are
  loaded). Unlocks: NAV-6 on tiles, WLD-13's ground rings, SHP-10's parts.
- Decisions: 0375, 0376.
- Touches: the terrain crate, its renderer hook, agent operations.

**Why.** WLD-3 is one image of 1 km: a larger world cannot keep every cell in memory or
write the whole image at each save.

**Build.**
1. Component `TerrainTiles { folder, tile_cells, cell_mm, step_mm, layers }`: a
   folder of tile files (16-bit heights, layer weights) in a format of its own with a
   version, named by tile column and row. A tile's side is a whole multiple of 8 m, so
   coarse grids of other modules line up with it.
2. Tiles load and unload with the cells of WLD-11. Edits run in the fixed step through
   WLD-3's edit path, in the order they were asked; an edit that reaches a tile that is
   not loaded is refused with a code, never dropped silently.
3. Edited tiles are simulation state: each loaded tile carries a version and a content
   hash, the state hash folds in the hashes of edited tiles only, and a save writes only
   tiles whose version changed (SHP-10).
4. The ground seam of WLD-3 works across tiles: one rectangle read may span tiles; changed
   rectangles and tile loaded and unloaded events are listed per tick; a per-layer table of
   numbers the game gives (how a material soaks, wears or slows) is stored and returned,
   never interpreted.
5. Drawing: tiles in rings of falling detail round each view, no cracks between rings or
   tiles, meshes and collider rows rebuilt off the tick for touched tiles only, under a
   stated cap per frame. Operations `terrain_tiles_create`, `terrain_tiles_info`, and
   WLD-3's sculpt, paint and sample operations accept either kind of terrain.

**Cost.** Nothing while no cell changes. An edit of 64 by 64 cells: 0.5 ms of tick. Drawing
grows with rings (the logarithm of view distance), not with world size: 1 ms of render CPU
for a 16 km view, both eyes. Measure and record all three.

**Done when.** A 64 km by 64 km world of 256 m tiles runs with a moving anchor in 1 GB;
the same edits give the same tile bytes and state hash on 1 and 4 threads, with tiles
loaded in a different real-time order; an edit, a save, an unload and a load give the
bytes back; reference image at a ring border; stability mode that digs while moving; the
budget lines above.

**Not in this package.** Caves, overhangs, round planets (see WLD-12).

## WLD-11 World cells: load and unload a large world by position

- Status (WLD-11): done 2026-12-07, PR 259, level usable, loading off the frame pending
- Proof (WLD-11): `cargo test -p engine-cells` (lead tick, budget, slow disk same hash, restore mid-arrival, kept cells, crossings, bake); its `large_world` in release: 100 km, 10,000 cells, two anchors, 216,000 ticks, at most 36 cells live, none kept; cli `world_cells` (no bodies while arriving, lockstep and late joiner, 1 and 4 threads, `world-cells.png`); stability `world-cells` long +0.44 MiB, `render-world-cells` long worst frame 14.5 ms on lavapipe; drift hash kept; Linux cloud container.
- Unchecked (WLD-11): Windows; a hardware GPU (frame budget); cells read in the asking tick until AST-8; SHP-10 save parts (kept cells live in `WorldCellState`, decision 0378).
- Tier: Opus. Size: L. Wave: 2.
- Needs: CORE-5 (added scenes); AST-8 for loading off the frame (without it cells load
  inside the tick that waits, and the package says so in its status line).
- Decisions: 0377, 0378, 0374.
- Touches: a new crate for world cells, one call in `crates/engine-core/src/sim.rs`,
  agent operations.

**Why.** A scene is all in memory today. Terrain tiles, crowds, fluids and weather each
need to know which part of a world is live, and should not each invent it.

**Build.**
1. Component `StreamAnchor { radius, keep }` on simulation entities (a player, a town, a
   camera rig), never the presentation camera, so every machine loads the same cells.
2. Resource `WorldCells { folder, cell_m, bands }`: the world cut into square cells, each
   an added scene file (CORE-5) plus what other modules store per cell. The loaded set is
   a pure function of anchor positions. A cell asked for at tick T becomes live at tick
   T + `lead` exactly; if its files are not ready by then the simulation waits, as AST-8
   does for a scene change, so the result never depends on disk speed.
3. Unloading writes the cell's changed entities to the save's part for that cell (SHP-10)
   and removes them; entities that cross a border change cell in id order. Until SHP-10
   lands, a changed cell is kept in the hashed `WorldCellState` (decision 0378).
4. Bands: `bands` are distances from the nearest anchor. A core hook answers "which band
   is this point in" for any module, so crowds, animation, fluids and sound scale their
   work by the same rule. Band 0 is full detail.
5. Operations: `world_cells_info` (loaded, waiting, memory, per band counts),
   `world_cells_bake` (cut one large scene into cell files by position), and a script
   query for a cell's state. Events when a cell goes live or leaves.

**Cost.** Anchor bookkeeping 0.1 ms a tick for 16 anchors. A cell going live adds at most
a stated number of entities per tick (default 500), so a headset frame never takes the
whole cell at once. Memory is bounded by anchors, not by world size.

**Done when.** A 100 km world of 10,000 cells runs with two anchors moving apart, memory
flat after an hour of ticks; the same input gives the same hash whether loading took one
frame or a hundred (supplied-clock test) and on 1 and 4 threads; a lockstep pair in
`net_simulate` loads the same cells; no frame longer than a stated limit on the software
renderer; stability mode; a skill page.

## WLD-12 Far from the origin: positions that stay exact, and views at any scale

- Status (WLD-12): done 2026-12-10, PR 317, level usable
- Proof (WLD-12): cli `far_origin` (drop 5,000 km out bit-equal with the origin; walker across four 20 m cell borders bit-equal with the same cells near the origin, within 0.1 mm of a walk without cells, drawn gap to its camera under 1e-6 m; `far-walk.png`, `far-scale-hand.png`, `far-scale-orbit.png` at scale 10,000); rehome 10,000 entities 0.066 ms release; stability `far-walk` long (heap +3.6 MiB = the bounded event log of 874 crossings), `render-far-scale`; drift hash kept; Linux cloud container, lavapipe.
- Unchecked (WLD-12): two-range depth composite; a headset at ViewScale other than 1; crowds, sprite hooks and height fog are not shifted to the view cell; a body carried across groups; Windows.
- Tier: Opus. Size: L. Wave: 2. Escalate before changing what `Transform` holds.
- Needs: WLD-11. Unlocks: worlds past about 8 km, one world seen from hand height and
  from orbit.
- Decisions: 0379, 0447.
- Touches: core (a new file beside `crates/engine-core/src/spatial.rs`), the physics
  backend's world set-up, `crates/engine-render/src/extract.rs`, the headset rig.

**Today.** `Transform` holds 32-bit floats. At 8 km from the origin a position moves in
steps of about 1 mm; at 1,000 km, of 6 cm; a planet's surface cannot be stood on.

**Build.**
1. New optional component `CellPosition { x, y, z }` (whole cells of WLD-11) beside
   `Transform`, which then holds the offset inside that cell. An entity without it is at
   cell zero, as today. The engine moves an entity to the next cell when it leaves one, by
   an exact whole-cell subtraction.
2. Everything that compares positions works in one frame at a time: physics runs one
   world per live group of neighbouring cells with its own origin; rays, overlaps, sound
   and navigation take the cell into account through one helper that returns a small
   relative vector. Bodies outside every anchor's physics radius are asleep and keep their
   state.
3. Drawing is relative to the view's cell, so there is no shimmer far out; depth holds
   from 5 cm to 1,000 km in one view (as built: two ranges, a far camera and a near camera
   over it, decision 0379; `ViewScale` scales both planes).
4. `ViewScale` on a camera or headset rig: the viewer's size against the world, so a hand
   can span a field or a continent. Pointer rays, grab reach (INP-6), sound distance and
   eye distance follow it.
5. Round worlds: say in the decision how tiles and cells sit on a sphere (six faces);
   build it only if the owner asks (the modules page, open questions).

**Cost.** None for a scene without `CellPosition`. With it: one compare per moving entity
per tick (10,000 entities 0.1 ms) and a subtraction per drawn instance.

**Done when.** A body dropped 5,000 km from the origin rests within 1 mm of where the same
drop rests at the origin, with equal hashes of the offsets; a character walks across four
cell borders without a visible step (reference images, pinned positions); a view at scale
1 and at scale 10,000 of one scene matches references; every pinned hash is unchanged.

## WLD-13 Far views: stand-ins for distant cells

- Status (WLD-13): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-11; WLD-9 for the ground part. FRM-5 helps and is not needed.
- Decisions: 0448.
- Touches: the world cell crate, `crates/engine-render/src/cull.rs`, a bake operation.

**Today.** Detail levels exist per model (decision 0080). A cell that is not loaded draws
nothing, so the world ends at the load radius.

**Build.** `world_cells_bake` also writes, per cell and per group of 4 by 4 and 16 by 16
cells, one merged low-detail mesh with one small texture (buildings, trees, ground). The
renderer draws stand-ins for cells outside the loaded set and fades to the real cell over
a set distance. Stand-ins are presentation only: nothing in the simulation reads them. A
cell edited at run time (ground dug, a building placed) marks its stand-in stale, and it
is rebuilt off the frame under a cap.

**Cost.** One draw per far group: under 100 draws and 0.5 ms of render CPU for a 100 km
view, both eyes.

**Done when.** A 100 km world shows its far side from a high view inside the frame budget
on the software renderer's scale; reference images near, far and at the fade; pixel-equal
frames with the feature off inside the loaded radius; rebuilt stand-ins after an edit, in
a test.

## WLD-14 Weather: wind, cloud, rain and warmth as one field

- Status (WLD-14): done 2026-12-09, PR 288, level usable
- Proof (WLD-14): decisions 0423, 0424; `cargo test -p engine-weather` (a front crosses 256 km in 1,200 ticks, the same on 1 and 4 threads; the same scene after a save mid-pass; rain reads at 500 m to 8 km sum equal; watch events); stability mode `weather-front`; `engine_budgets weather_budgets` 0.24 ms (4-core Linux cloud container, release).
- Unchecked (WLD-14): drawing (REN-14); the budget on a desktop. Global `Wind` (PR 306, decision 0423): `cargo test -p engine-weather --test weather` (camera cell sets it, gustiness kept, none added to a scene without `Wind`).
- Tier: Opus. Size: M. Wave: 2.
- Needs: CORE-10 (slow systems), PHY-7 (`Wind` in core), CORE-8 (noise). REN-14 draws it.
- Decisions: 0423, 0424.
- Touches: a new crate for weather, agent operations, script host.

**Today.** `Sky` and `TimeOfDay` (REN-8) turn the sun. Nothing says where it rains or
which way the wind blows.

**Build.**
1. Resource `Weather { cell_m, size, recipe, seed }` and its state: a coarse grid (default
   1 km cells) of integers per cell: wind (two parts), cloud cover, rain or snow rate,
   temperature, humidity. The module moves them (wind carries cloud and wet air, set by a
   recipe of pressure centres from seeded noise) as a slow system, a strip of cells per
   tick.
2. Games steer and read it: operations and script calls `weather_sample` (a point; as
   built, `points` of the operation `weather_read`, decision 0424),
   `weather_read` (a rectangle at a chosen cell size, integers, into the caller's array:
   the read the fluid packages use), `weather_set` (paint a value or a front), events when
   a watched cell crosses a threshold the game gave. What rain does (fill a river, wet a
   road, grow a crop) is the game's: the module adds no water and harms nothing.
3. It writes the global `Wind` of PHY-7 at the main anchor, and answers per-cell wind for
   modules that ask (PHY-12, WLD-4, AUD).
4. `TimeOfDay` may feed warmth (day against night); without it the recipe alone does.

**Cost.** 256 by 256 cells, a sixteenth per tick: 0.2 ms a tick. It grows with cells per
tick, which the game sets, never with entities.

**Done when.** A front crosses a 256 km map in a pinned number of ticks with the same
hash on 1 and 4 threads and after a save mid-way; `weather_read` at two cell sizes sums
to the same rain; a scene without `Weather` is unchanged; the budget line; stability mode;
a skill page.
