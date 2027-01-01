# Roadmap: world building, second page (WLD)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-11 by the fourth plan refresh (decision 0334), when
[world.md](world.md) had reached the size limit: WLD-1 to WLD-14 stay there, but WLD-13, moved
here when it was built. Decision
numbers: the area's own (0425 to 0439) are used; these packages hold numbers lent by other
areas (decision 0334).

## Area rules

The first five are those of [world.md](world.md), unchanged.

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
  (skill `engine-add-scene-or-mode`). Prove a feature on a new variant scene; do not edit
  the proof games under `games/`, whose hashes are pinned.
- These packages are optional world modules: "Rules for these modules" in
  [modules.md](modules.md) hold, and so does your row of "Seams added" there.
- An amount that builds up (what a cell of ground holds, the stage of a plant) is an
  integer, and every move of it is exact: what leaves one place arrives in another. A ledger
  in the state and a test prove it, as the fluid ledger does.

## WLD-13 Far views: stand-ins for distant cells

- Status (WLD-13): done 2026-12-16, PR 471, level usable
- Proof (WLD-13): PRs 427 (flat), 471 (round); decisions 0448, 0756; cli `far_views` (100 km flat world: 48 draws high, hook 0.1 ms; fade; rebuilt tower and ground; pixel-equal inside) and `far_views_round` (20 km planet cut by face: 91 draws whole, none past the horizon; rebuilt tower; pixel-equal inside); images `far-views-{high,near,fade}`, `far-views-round-{high,low}`; Linux cloud, lavapipe.
- Unchecked (WLD-13): hardware GPU, headset; the worker thread windowed; ground painted while loaded keeps its baked colour; edits before a save show after a revisit; no stability mode; round ground edits are not read back.
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-11; WLD-9 for the ground part. FRM-5 helps and is not needed.
- Decisions: 0448.
- Touches: the world cell crate, `crates/engine-render/src/cull.rs`, a bake operation.

**Today.** Detail levels exist per model (decision 0080). A cell that is not loaded draws
nothing, so the world ends at the load radius.

**Build.** `world_cells_bake` also writes, per cell and per group of 4 by 4 and 16 by 16
cells, one merged low-detail mesh coloured per vertex (buildings, trees, ground; as built no texture, decision 0448). The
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

## WLD-15 Round worlds: terrain and cells on six faces

- Status (WLD-15): done 2026-12-11, PR 385, level slice
- Proof (WLD-15): `cargo test -p engine-core --lib round`, `-p engine-cells --lib round`, `-p engine-terrain --test round` (edges bit-equal, a hole across an edge, far-side drop, walk through a corner, save parts), `-p engine-cli --test round_world` (`examples/round-world`, references `round-world`, `round-world-whole`, `-whole-far` at view scale 10,000); stability `round-world`, `round-world-render`, drift hash unchanged; cloud container, software GPU.
- Unchecked (WLD-15): OWN-1 of 2026-12-11: headset frames timed, p50 1.17 to 1.54 ms (one 8.5 ms max in `world`, likely load); the walk closes to 4 mm (the character's 32-bit heading; within 1 mm of a smooth sphere's); crossing cost is zero (decision 0605) but no headset frame was timed; `NavSurface` from tiles; edge normals are one-sided.
- Tier: Opus. Size: L. Wave: 2. Escalate before changing what `CellPosition` or a tile file
  holds.
- Needs: WLD-9, WLD-11, WLD-12. Unlocks: PHY-15, WLD-18 on a globe, a world that is walked
  round and seen whole.
- Decisions: 0605, 0606.
- Touches: `crates/engine-terrain/src/tiles.rs`, `crates/engine-cells/src/lib.rs`,
  `crates/engine-core/src/frame.rs`, the navigation crate's planet bake, a new example
  scene.

**Today.** A round world is a point-gravity scene (skill `sproutyard-round-worlds`): a
`GravityWell`, a character whose up follows its position, and navigation on a `NavSurface`
whose ground is a collider the game supplies. Terrain tiles (WLD-9), world cells (WLD-11)
and exact positions far out (WLD-12) are flat. Decision 0447 says how they would sit on a
sphere, to be built when the owner asks. The owner asked on 2026-12-11 (the modules page,
open question 1).

**Build.**
1. Component `RoundWorld { radius_m, face_cells }` on the planet entity: six square faces of
   `face_cells` by `face_cells` world cells, pushed out from a cube (decision 0447). A place
   is a face, a cell on it and an offset. Say in the decision how `CellPosition` carries the
   face so that every flat scene keeps its bytes and hashes.
2. Crossing a face edge maps the cell and turns the offset and the velocity by the fixed
   quarter turn between the two faces, exact for whole cells. Physics groups, rays, sound
   and the relative-vector helper of WLD-12 work across an edge and at the eight corners,
   where three faces meet.
3. `TerrainTiles` on a round world: one tile grid per face, heights in whole millimetres
   above the sphere along the line from its centre. Tiles on two sides of an edge share
   their border heights, so no crack shows. Sculpt, paint, streaming and per-tile saves work
   as on flat ground, within a face and across an edge.
4. The ground seam answers per face: a rectangle read at a chosen cell size, a version and
   the changed rectangles, as on flat ground; a rectangle that crosses an edge is refused
   with a stable code, and the reader asks each face. `NavSurface` may take its ground from
   the tiles instead of a probe.
5. Stream anchors load cells by distance over the surface, across edges. Tile meshes are
   bent to the sphere when they are built, so the curve is real geometry.
6. Operations take a face wherever they take a cell; `terrain_tiles_info` and
   `world_cells_info` report per face.

**Cost.** None for a scene without `RoundWorld`. With it: the cell compare of WLD-12 per
moving entity, one table lookup when an entity crosses a face edge, and tile meshes that
cost what flat ones do. State the cost of a crossing and show it holds a headset frame.

**Done when.** A character walks round the world through four faces and one corner and comes
back within 1 mm of its start, with pinned hashes; a body dropped on the far side rests as
the same drop rests on a flat tile, within 1 mm; a hole dug across a face edge is one hole
(equal heights on both sides, a reference image); a save made on one face loads with every
edited tile; views at `ViewScale` 1 and 10,000 match references; every flat scene's hash and
image is unchanged; a stability mode; the round worlds skill is updated.

**Not in this package.** Fluids, weather and crowd bands across the edges (PHY-15). Far
stand-ins for faces a long way off (WLD-13, as a pending part). Caves and overhangs (the
modules page, open question 3). Worlds without ground.

## WLD-16 Ground stores: named amounts in the ground

- Status (WLD-16): done 2026-12-11, PR 390, level slice
- Proof (WLD-16): `cargo test -p engine-terrain --test stores` (100 cells moved with both ledgers exact, unload and load keep the bytes, ten tiles ten parts, spreading equal on 1 and 4 threads, water soaked and sprung back with the fluid and store ledgers summing to the start); budget `ground_store_budgets` 0.13 ms a tick; stability `ground-stores` (state hash 9b62c363 at 600 ticks); drift hash unchanged; cloud container, no GPU.
- Unchecked (WLD-16): spreading stops at round-world face edges; no headset frame timed; a game shader reading a store as a data image waits for REN-15; long soak only on a cloud container.
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-9; SHP-10 for parts in a save; PHY-10 for the exchange with fluids (without it
  that exchange is a part left pending). Unlocks: WLD-18.
- Decisions: 0579, 0580.
- Touches: `crates/engine-terrain` (a new file), the core ground hook,
  `crates/engine-agent/src/terrain.rs`, script host.

**Today.** Terrain holds heights, four painted layers and, per layer, a few numbers the game
owns (the ground seam). Nothing holds an amount per place: how much ore lies under a field,
how wet the soil is, how deep the snow. A game keeps a grid of its own, which is not
streamed, not saved in parts and not seen through the ground seam.

**Build.**
1. Component `GroundStores { stores }` beside `Terrain` or `TerrainTiles`: up to eight named
   stores, each a grid of unsigned integers per ground cell, at a cell size that is a whole
   multiple of the terrain's (8 m by default), with a unit the game names and a cap per
   cell. Stores live in the terrain's tiles: they stream, hash and save with them.
2. Exact moves only. `take`, `give` and `move` between a cell and the caller's count, or
   between two stores, return what was really moved. A ledger per store (total, given,
   taken) is in the state.
3. Spreading, for a store that asks for it: an amount evens out toward its neighbours at a
   rate the game gives, in whole units and a pinned order, as a slow system (CORE-10), the
   same on any thread count.
4. Reads through the ground seam: a rectangle of one store at a chosen cell size into the
   caller's array, a version and this tick's changed rectangles; events when a watched cell
   crosses a threshold the game gave.
5. Operations and script calls `terrain_store_read`, `terrain_store_edit` (an amount in a
   shape, the pattern of `terrain_edit`) and `terrain_store_info`. With fluids (PHY-10): one
   call pair that moves a volume between a fluid cell and a store, so soaking and springs
   lose nothing. The game decides when and how fast.
6. A store may start from a short recipe (noise, masked by height, slope and layer), worked
   out per tile when the tile is first made.

**Cost.** None without the component. A store costs its bytes (a tile of 128 by 128 cells at
two bytes: 32 KB) and work only where it is edited or spreads; spreading 65,536 cells, a
sixteenth per tick, stays under 0.1 ms a tick.

**Done when.** A test takes an amount out of 100 cells and gives it to another store with
both ledgers exact; a tile that unloads and loads keeps its amounts and the hash; ten
changed tiles save as ten parts; spreading reaches a pinned state on 1 and 4 threads; water
poured on dry ground and drawn back leaves the fluid ledger and the store ledger summing to
the start; a scene without the component is unchanged; a budget line; a stability mode; a
skill page.

**Not in this package.** What an amount means (what ore is worth, how a crop grows, when
snow melts): the game's. Drawing a store: a game shader reads it as a data image (REN-15).

## WLD-17 Scatter as state: plants and rocks to take, fell and plant

- Status (WLD-17): done 2026-12-11, PR 394, level usable, OWN-1 pending
- Proof (WLD-17): `cargo test -p engine-scatter --test state` (a tree out of 100,489 carried and planted, kept by save, load and restore, hash 1091ae9e; stage pass same on 1 and 4 threads; changed cells in grouped parts, 1003), `-p engine-cli --test scatter` (`scatter-forest` hash 42981ccd and image, a camera ray names the copy at its centre, the operations; meadow unchanged); stability `scatter-forest` long; budget `scatter_state_budgets` (pass 0.042 ms a tick, take and put 0.06 ms); 4-core cloud.
- Unchecked (WLD-17): the hand is a script using a camera ray, not an INP-6 `Hand` (a game passes `HandState`'s ray to `engine.scatterRay`); streaming with world cells; taking out as a prefab; a hardware GPU.
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-4; SHP-10 for parts in a save; INP-6 for a hand's target.
- Decisions: 0581.
- Touches: `crates/engine-scatter` (new files), `crates/engine-agent/src/scatter.rs`, script
  host.

**Today.** `Scatter` places a hundred thousand copies from a seed and a recipe, and
placement is computed, not stored (WLD-4). So no copy can change. A tree cannot be felled, a
rock cannot be lifted, nothing can be planted where the recipe put nothing, and a hand's ray
names no copy.

**Build.**
1. Component `ScatterState` beside `Scatter`: what differs from the computed placement, per
   scatter cell: copies removed, copies added (place, turn, scale, kind), and for a changed
   copy a stage and two numbers the game owns. A scatter without it is as today, and an
   untouched cell stores nothing.
2. Take out and put back, the pattern of `crowd_take` (NAV-5): `scatter_take` turns one copy
   into a real entity from the item's prefab at the same place, to be carried, cut or
   thrown; `scatter_put` makes an entity or a kind a row again at a point. A row keeps its
   id across saves.
3. Stages: an item names a model per stage (seedling, grown, stump). `scatter_set_stage`, or
   a slow system the game registers, moves rows between stages by filter and in slices, so a
   forest grows without an entity per tree.
4. Finding: `scatter_find` (the nearest copies to a point or along a ray, bounded and paged)
   and an answer on the ray hook, so a hand's target (INP-6) names a copy and the game
   decides what a grab there means. `scatter_count` per cell, kind and stage.
5. Drawing and colliders follow the state in the tick it changes, and only the touched cell
   is rebuilt. The state streams with world cells and saves in parts.

**Cost.** None without the component. An untouched cell costs nothing, a changed copy 16
bytes. A take or a put rebuilds one cell's draw data: state the time for a cell of 1,000
copies. A stage pass over 100,000 rows in slices stays under 0.1 ms a tick.

**Done when.** A scripted hand takes one tree out of a forest of 100,000 copies, carries it
and plants it elsewhere; after a save and a load the first place is empty and the second
holds the tree, with pinned hashes; a stage pass moves every row once per period on 1 and 4
threads; `scatter_find` along a ray names the copy a reference image shows; the
`scatter-meadow` hash and image are unchanged; a budget line; a stability mode.

**Not in this package.** What felling yields and how fast anything grows: the game's.
Breaking an item into pieces (PHY-16).

## WLD-18 World recipes: a whole world from one seed file

- Status (WLD-18): done 2026-12-11, PR 398, level slice
- Proof (WLD-18): `engine-terrain` lib `recipe` (a tile same first or last, 1 and 4 threads; borders; two seeds in range; lee drier; round) and test `recipe` (tiles, hash, store start, climate seam, changed and bad file); cli `world_recipe` (pinned hash and `world-recipe.png`, 1 and 4 threads, weather from climate, ops under 2 KB); stability `world-recipe`; coarse 1024x1024, 16 passes: 228 ms on 4 threads, 494 ms on 1, 12 MB kept. Linux cloud container, lavapipe.
- Unchecked (WLD-18): a round recipe only in unit tests (no round example or image); Windows; a hardware GPU; a changed recipe under a save with edited tiles.
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-9, WLD-4, WLD-14, WLD-16. WLD-15 for a round world (without it a recipe makes
  flat worlds, and the round part is left pending).
- Decisions: 0582.
- Touches: `crates/engine-terrain` (a new file), `crates/engine-weather/src/recipe.rs`,
  `crates/engine-scatter/src/place.rs`, agent operations.

**Today.** Each module is seeded apart: `TerrainNoise` shapes heights, a weather recipe sets
pressure centres, each `Scatter` has a mask of its own, and nothing ties them. An agent that
wants an island world with a dry side writes four recipes that know nothing of each other.

**Build.**
1. One file with a version, `<name>.world.json`: a seed and a short list of stages an agent
   can write in few tokens: land and sea (continents from noise, a sea level), relief
   (ranges, and a fixed number of shaping passes), climate (warmth by latitude or along one
   axis, wet and dry sides from the usual wind), surface layers by height, slope and
   climate, starting amounts for ground stores (WLD-16), and scatter rules by layer and
   climate.
2. Every stage is a pure function of the seed and a place, so any tile is made alone, in any
   order and on any thread, with the same bytes. Stages that need a wide view (where rivers
   run) work on one coarse grid for the whole world, made once and cached with a bound.
3. `world_recipe_preview` answers under 2 KB without making a tile: the share of land, the
   shares of each climate and layer, the amounts per store, and a small image per stage on
   request. `world_recipe_check` names a stage that cannot be met (no land above the sea).
4. A tile made from a recipe is stored only once it is edited (decision 0376). The recipe's
   hash is in the scene and in the save, so a changed recipe is noticed and reported.
5. Weather may start from the recipe's climate; a game without the weather module still gets
   the layers.

**Cost.** The coarse pass, once per world: state its time and memory for a grid of 1,024 by
1,024. A tile costs what WLD-9's budget for a noise tile already allows.

**Done when.** One recipe gives the same bytes for a tile made first and made last, on 1 and
4 threads (a test); two seeds give worlds whose preview numbers differ and stay inside the
ranges the recipe states; a reference image of a coast with layers and scatter by climate; a
skill page with one worked recipe.

**Not in this package.** Towns, roads and anything a game would call content. A history of
the world.

## WLD-27 Big world changes without a hitch

- Status (WLD-27): open; waits for a game's ask, after CORE-12 (decision 0810's long-skip note).
- Tier: Opus. Size: L (split the ground half from the rest if it grows). Wave: 3.
- Needs: nothing; CORE-12 first by order.
- Decision numbers: 0877.
- Touches: `crates/engine-core/src/ground.rs` and `module.rs` (seams), `crates/engine-terrain`,
  `crates/engine-nav` (crowd rows), `crates/engine-scatter`, a new test file in
  `crates/engine-cli/tests/`.

**Today.** Ground changes come only as strokes (`GroundAccess.edit`: raise, lower, smooth,
flatten, paint in a circle), and every chunk a change touches has its mesh and collider
rebuilt in that same tick, with no cap: a change over the whole map is one long tick on every
peer. Crowd rows move only by goals or by taking a row out as an entity and putting it back;
scatter plants one row per call. Water already redraws at most 32 chunks a tick.

**Build.**
1. The ground seam gets "set heights and layer weights in a rectangle" in whole
   millimetres, the same code as strokes underneath. It is WLD-28's write path
   (`GroundBulk`), which also writes tiles that are not loaded.
2. Terrain rebuilds changed chunks under a per-tick cap, in a fixed order (by chunk index,
   never by camera), so every machine rebuilds the same chunks on the same tick; colliders
   follow that order, meshes are drawing only. A read of a changed but not yet rebuilt chunk
   reads the new heights (the grid is current; only its mesh and collider wait).
3. Bulk forms in the crowd and scatter seams: place many rows from a list, move rows by list.
4. Report the queue length (chunks waiting) in the terrain's info.

**Cost.** A bulk change spreads over ticks; each tick pays at most the cap.

**Done when.** A change over a whole 4 km terrain plus 100,000 scatter rows and 10,000 crowd
rows keeps every tick under a stated budget and every drawn frame under its budget, ends on
the same hash on 1 and 4 threads and through a save while chunks still wait, and a lockstep
session rebuilds the same chunks on the same tick on every peer.

## WLD-28 Ground that changes far from every player

- Status (WLD-28): open; waits for a game's ask (decision 0891).
- Tier: Opus. Size: L (split the far store from the readers if it grows). Wave: 3.
- Needs: WLD-9 and WLD-19 (tiles, coarse reads; on main). Shares its write path with WLD-27
  and PHY-19: whichever is built first builds the write path, the others use it.
- Decision numbers: 0892.
- Touches: `crates/engine-core/src/ground.rs` (the write seam), `crates/engine-terrain/src/tiles.rs`
  and `lib.rs`, `crates/engine-cells/src/far_draw.rs` (stale stand-ins), a new test file in
  `crates/engine-cli/tests/`.

**Today.** A stroke over a tile that is not loaded is refused (`terrain.tile_unloaded`), the
same on every machine (decision 0890). Tiles load round every `StreamAnchor`; one costs about
460 KB a tile (radius 100 m: 16 tiles, 8 MB, 47 ms of loading over 9 ticks), and it keeps
everything in its cells live at full rate. Coarse reads over unloaded tiles (WLD-19: 16 by 16
samples a tile, kept up to 4,096 tiles) are a pure function of the component, so they already
show past edits, but nothing can write there. Slow changes everywhere (water wearing ground,
slides, digging where nobody is) need ground that changes while unloaded, coarse and spread
over ticks, the same on every machine, and right when a player arrives.

**Build.**
1. One write path, `GroundBulk` beside `GroundAccess` (the seam PHY-19 names): add or set
   whole height steps (and optionally one layer) over a rectangle on the coarse lattice of
   the tiled ground (16 samples a tile side, 4 m for 64 m tiles), returning what was applied
   at the u16 limits. PHY-19's bulk ground writes and WLD-27's "set heights in a rectangle"
   are the same call: one path, one ledger of whole steps.
2. Loaded tiles: the write spreads each coarse sample's steps over the fine vertices of its
   cell in a fixed order (remainders to the lowest index first), so the fine total equals the
   coarse total exactly. It is kept as one bulk edit on the tile, and rebuilds follow WLD-27's
   capped queue (or today's same-tick rebuild until WLD-27).
3. Unloaded tiles: the write goes into a far store per coarse sample (only for tiles
   written, sized in step 5), in `TerrainTiles` beside `edited`. It is in the state hash
   and saved as one part per tile, like edited tiles. Coarse reads add it at once, so the
   coarse fluid grid, weather's ground per cell (WLD-24), navigation over unloaded ground and
   far stand-ins see the change before any player arrives. A stand-in whose ground changed
   is marked stale and rebuilt under far views' cap.
4. A tile that loads applies its base, then its edits, then its far store spread as in
   step 2, folds the store into one bulk edit and clears it, all in the fixed step. Every
   machine loads it in the same tick and gets the same bytes. The hash after a load is the
   one before it.
5. A joining player gets the far store in the snapshot, since it is scene state. A save and
   a server that keeps its world (NET-19) carry it as parts. Per written tile it holds 16 by
   16 cells of an `i32` change and two `u16` bounds, 2 KB a tile, so a 4 km world of 4,096
   tiles is 8 MB at most. Past a stated limit a write is refused with a code. It is a new
   save part kind, and a save without it loads with an empty store, so old saves need no
   migration.
6. Cost is a slow-system pass (CORE-10) a game drives at its own rate: a write is an array
   add; the rebuilds it causes go under the caps above.
7. Exact amounts. The unit is the vertex step: one `step_mm` at one fine vertex, a volume of
   `step_mm` times the vertex's cell area, an integer that `GroundBulk` and its report also
   give in mm³. A call asks for whole vertex steps per coarse cell, so nothing is rounded
   inside the engine; turning metres into steps is the caller's one rounding.
   - Each coarse cell owns its fine vertices half-open, so the vertex row a tile shares with
     its neighbour belongs to the neighbour's first cell. It is written into both tiles'
     grids, as strokes already do, and counted once.
   - The spread of step 2 gives each owned vertex an equal share, with the remainder going
     to the lowest index first. A vertex at a limit takes what it can and passes the rest on
     in the same order.
   - The limits are the u16 bounds and an optional floor and ceiling in mm that the call
     passes, one number or one per cell, for a game's own bedrock or height bound. What
     cannot fit stays unmoved and is reported so.
   - For an unloaded tile, the first write builds its grid once (about 3 ms) and keeps the
     lowest and highest fine height of each coarse cell in the far store. A write takes at
     most what the equal spread is sure to fit between those bounds and the call's limits,
     and the bounds move with each write. The amount reported at write time is then exactly
     what lands when the tile loads, on every machine.
   - The report holds the moved vertex steps per coarse cell (the applied amount, not the
     asked one), their sum, and the mm³ of each.
8. What moved, for a game's own layers. Every change to the tiled ground goes into one list
   for the tick: `GroundBulk` writes, strokes on loaded tiles, and PHY-19's wear.
   - The list is `GroundChanges`, read through the seam. Each entry holds the tile, the
     coarse cell, its centre in metres, the vertex steps moved (signed), the mm³, and the
     cell's lowest and highest fine height after the change.
   - It is written in the fixed step, in tile and cell order, and emptied at the next tick's
     start, so it is the same on every machine and never saved.
   - A game reads it after the writes: in Rust through the seam's read call (engine-sdk), in
     a script through `engine.groundChanges()` (plain objects, paged past 4,096 entries).
   - With its own soil, clay and stone depths per point, a game knows what came out (the
     negative steps, deepest layer first from the old surface) and what is now exposed (its
     layer at the new lowest height). The layers stay in the game's state; the engine names
     none.
   - Past 65,536 entries in a tick, the entries of one tile merge into one per coarse cell
     (still exact), and the list says so.

**Rejected.** Loading a tile for each far write (option b of 0890): about 460 KB and 3 ms per
tile each time, too dear for change that never stops. Exact fine detail far away: no use
asks for it, and a player arriving sees the coarse change spread smoothly.

**Done when.** Ground changed on a tile far from every anchor reads changed through the
coarse seam in the next tick. A player who then walks there loads it with the same bytes on
two peers, and a hash on 1 and 4 threads. The fine total equals the coarse total. Save, load
and a late join while far writes are pending give the same hash. A slow pass writing 1,000
coarse cells a second across a 4 km world stays under a stated budget, with memory bounded.
PHY-19's coarse wear books the same whole steps over a tile nobody is near as over a
loaded one. The reported amounts equal the fine heights' change after a load, also across
tile edges, at the u16 bounds and at a call's floor. `GroundChanges` is the same list on two
peers, in a script and in Rust.
