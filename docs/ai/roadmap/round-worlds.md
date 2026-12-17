# Roadmap: round worlds that match flat lands

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-17 by the fifth plan refresh (decision 0335), when a game
on the engine measured a round world at scale and listed what works on flat land and not on
a round world. The packages keep their areas' prefixes; this page holds them because they
share one scene and one set of rules. Decision numbers: these packages hold the last spares
of the core (0359), platforms (0599) and tools (0652 to 0654) areas (decision 0335).

## Area rules

- The rules of [world-2.md](world-2.md) and of the package's own area page hold.
- A round world is WLD-15's design (decisions 0605, 0606): positions stay in the planet's
  frame, and only flat grids (tiles, cells, fluid and weather fields) use faces, side by
  side in the face strip. A module that needs the ground of a round world reads it through
  the ground seam one face at a time; it never learns the terrain's tiles.
- A flat scene keeps its bytes, hashes and images. A round scene that does not opt in to
  the new component keeps them too.
- **The scale scene.** NAV-7 lands a new example folder, round-world-scale: one round world over a
  kilometre in radius with streamed terrain tiles 25 to 45 m above the sphere, a coarse sea,
  world weather, 2,000 crowd rows and two hands, with a stability mode and its tick time.
  Every package here proves itself on a variant of it, and adds its tick and frame cost
  there. The scene is the engine's own: no game's content, names or numbers.

## NAV-7 Crowds and paths on round ground

- Status (NAV-7): done 2026-12-17, PR 496, level usable
- Proof (NAV-7): `cargo test -p engine-nav --test round_ground` (5 tests: cells on seam ground within 2 mm, steep plateau sides closed, 300 rows within 5 cm, a capped change followed, unloaded cells keep their ground, same hash on 1 and 4 threads and after a snapshot with reads waiting) and `--test round_world_scale` (streamed terrain on a 1.3 km world: over 1,000 rows within half a cell, `nav_path` corners on the ground, a raised hill followed). Scene round-world-scale/crowd, stability mode round-world-scale. 2,000 rows 1.87-2.02 ms a tick vs 1.87-2.06 ms without. Decision 0359.
- Unchecked (NAV-7): the scale scene has terrain and the crowd only (no sea, weather or hands yet); unloaded ground waits for WLD-19; no GPU look.
- Tier: Opus. Size: M. Wave: 2. Escalate before changing how a saved surface is read.
- Needs: WLD-15, NAV-6. WLD-19 for ground far from the anchors (until then rows there walk
  on the last ground they knew).
- Unlocks: crowds on a round world that walk on its hills; KIT-20's workers on a planet.
- Decisions: 0359.
- Touches: `crates/engine-nav/src/ground.rs`, `crates/engine-nav/src/lib.rs` (the bake),
  a small hook in `crates/engine-core/src/ground.rs` filled by the terrain module, a new
  example and stability mode.

**Today.** `NavSurface` cells take their ground from ray casts against colliders, and
streamed round terrain has colliders only round the anchors, so rows and `nav_path` corners
lie on the bare sphere while the ground stands tens of metres above it. NAV-6 reads the
ground seam, but only for a flat `NavArea` (listed unchecked under WLD-15 and NAV-6).

**Build.**
1. `NavGround` beside a `NavSurface` (the same component NAV-6 put beside a `NavArea`): the
   surface's ground comes from the seam. Each navigation cell finds its face and face point
   by the round world's cube map, and its height is the seam's height there above the
   sphere. Slope and sea level close cells as the probe does; layer costs as on flat ground.
2. The seam's changed rectangles queue the navigation cells under them, read up to
   `cells_per_tick` a tick, oldest first, as on flat ground.
3. A cell over no ground (a tile not loaded) keeps the last ground it read; a cell never
   read stands on the sphere at the surface's radius and stays open, so a crowd may cross
   ground it has not seen. WLD-19 then answers such cells from the tile files or noise.
4. The terrain module tells the seam the face side of its strip (a new hook in core: the
   strip and its side are the terrain's, the cube map is core's).
5. The scale scene (area rules) with its stability mode, and today's tick time measured on
   it before the change.

**Cost.** Nothing without `NavGround`. The first bake reads every cell once; a change reads
only the cells under it, capped per tick. State both in the decision.

**Done when.** On the scale scene no row and no corner of a `nav_path` is more than half a
cell below the seam's ground, before and after a hill is dug; rows route round a ridge they
cannot climb; a stroke is followed within the ticks its cap allows; the same hash on 1 and 4
threads and after a snapshot taken with reads waiting; tick time stays within 5% of the
probed surface on the same scene; every flat and probed hash unchanged.

**Not in this package.** Ground for unloaded tiles (WLD-19). Colliders standing on the
ground (use `NavObstacle`, as on flat ground).

## PHY-18 Fine water on round worlds

- Status (PHY-18): done 2026-12-17, PR 497, level usable
- Proof (PHY-18): `cargo test -p engine-fluid --test round_fine` (5 tests: water poured at a face edge level within 3 mm over both faces at fine scale, at a cube corner over three; tiles close and reopen across an edge with the ledger exact; same hash on 1 and 4 threads and after a save; gases refused with their own message). Scene round-world-scale/fine-water, stability mode round-world-fine-water: a source 6 m from an edge, water runs onto the next face. Edge tiles cost what flat ones do (within noise, ignored timing test). Decision 0599.
- Unchecked (PHY-18): poured from a real hand (a source stands in); no drawing (WLD-20). The scene's p99 (was 8 to 10 ms) is about 6 ms since WLD-19 skips dry cells in the coarse step; budget 8 ms.
- Tier: Opus. Size: L. Wave: 2. Escalate before changing a fine tile's saved form or the
  volume ledger.
- Needs: PHY-15, PHY-9 (fine tiles).
- Unlocks: splashes, pouring and small streams at hand scale on a planet.
- Decisions: 0599.
- Touches: `crates/engine-fluid/src/fine.rs`, `crates/engine-fluid/src/lib.rs` (the round
  check), the round edge table in core (read only).

**Today.** A round `FluidField` with fine tiles or gases is refused at load with "fine tiles
and gases are not built for round worlds" (decision 0608 left them out).

**Build.**
1. Fine tiles open over coarse cells of any face. A tile wholly inside a face steps as on
   flat ground.
2. A fine tile on a face edge reads its neighbour across the edge through the edge table,
   with the quarter turn applied to its flow, as coarse cells do; at a corner the decision
   says the carry rule, as 0608 does for coarse cells.
3. Opening, closing and handing volume between fine and coarse cells work across an edge,
   and the ledger stays exact.
4. Gases stay refused on a round world, with their own message.

**Cost.** None for a field without fine tiles. A fine tile on an edge costs one table lookup
per border cell more than an inner tile; the fine budget measured on the scale scene stays
within 10% of the same tiles on flat ground.

**Done when.** Water poured from a hand onto a face edge spreads over both faces and at a
corner, with the volume exact by the ledger; fine tiles open and close across an edge
without a seam in level; the same hash on 1 and 4 threads; every flat hash unchanged; a
stability mode.

**Not in this package.** Gases on round worlds. Drawing (WLD-20).

## WLD-19 Ground everywhere: unloaded tiles answered coarse

- Status (WLD-19): done 2026-12-17, PR 498, level usable
- Proof (WLD-19): `cargo test -p engine-terrain --test coarse_ground` (4 tests: coarse equals loaded within one height step on flat tiles, a file tile and an edited tile, and on every face of a round world; finer reads over unloaded tiles still find no ground; a world-wide sea with one anchor holds water on every face, ledger exact; same hash on 1 and 4 threads and after a snapshot); `cargo test -p engine-nav --test round_world_scale` (far rows stand on the coarse ground). Scene round-world-scale/sea, stability mode round-world-sea. Decision 0652.
- Unchecked (WLD-19): answers are worked out in the step on first read, not filled off it (decision 0652 says why); loaded tiles also answer coarse reads from their samples, so tiles streaming in never move a coarse sea (sea p99 0.16 ms, was 14 ms).
- Tier: Opus. Size: M. Wave: 2. Escalate before changing what a tile file holds.
- Needs: WLD-9, WLD-15.
- Unlocks: a world-wide coarse sea and crowds over the whole world (NAV-7's far rows).
- Decisions: 0652.
- Touches: `crates/engine-terrain/src/tiles.rs`, `crates/engine-terrain/src/round.rs`,
  `crates/engine-terrain/src/lib.rs` (the seam's functions).

**Today.** The seam answers only loaded tiles. A fluid field whose ground comes from
terrain treats cells over unloaded tiles as wall, so with streamed ground a sea exists only
round the anchor.

**Build.**
1. A read at a cell size of a tile's coarse step or larger, over a tile that is not loaded,
   is answered from the tile's file when it has one (heights only, decimated) and from the
   terrain's noise when it does not. No mesh, collider or body is made.
2. Answers come from a small bounded cache of coarse tile heights, filled off the fixed
   step and read in it only when present, so a read never waits on the disk. What is not
   there yet answers `NO_GROUND` and is listed as changed when it arrives.
3. When a tile loads or unloads its rectangle is listed as changed, as now, so readers
   re-read the finer or coarser answer.
4. Flat tiled ground answers the same way.

**Cost.** The cache's memory, stated and bounded. A read of loaded ground costs what it
does now.

**Done when.** A world-wide coarse sea on the scale scene holds water over every face with
one anchor; NAV-7's rows far from the anchor stand on the coarse ground; the coarse answer
equals the loaded tile's at the same cell size within one height step; hashes are the same
whatever the disk's speed; every scene without a coarse read keeps its hash.

**Not in this package.** Colliders for unloaded ground.

## WLD-20 Water drawn on round worlds

- Status (WLD-20): done 2026-12-17, PR 499, level usable
- Proof (WLD-20): `cargo test -p engine-fluid --test round_surface` (water across a face edge and a corner meets within 1 mm; still water lies at one radius with outward normals; the hook places chunks on the sphere and draws far faces coarser; fine tiles on an edge bend and meet; ignored cost test, round 1.095x flat in callgrind instructions); `cargo test -p engine-cli --test round_world water_draws_on_the_planet` (near, far and edge references). Scene round-world/water, stability mode round-world-water-render. Decision 0653.
- Unchecked (WLD-20): render budget judged on a software GPU only (hardware pass later); the scale sea scene has no surface (its hash would move), so cost is the round_surface bench, not that scene; flow scroll on the round shader moves in face coordinates.
- Tier: Opus. Size: M. Wave: 2. Escalate before changing a flat surface chunk's vertices.
- Needs: PHY-15, WLD-10; PHY-18 for fine surfaces (that part only).
- Unlocks: seeing the sea and rivers of a planet.
- Decisions: 0653.
- Touches: `crates/engine-fluid/src/draw.rs`, the bending helper of
  `crates/engine-terrain/src/round.rs` (read only).

**Today.** `FluidSurface` on a round field is accepted and draws nothing (listed unchecked
under PHY-15).

**Build.**
1. Surface chunks per face of the strip, bent to the sphere when they are built, as terrain
   tile meshes are; levels are heights above the sphere.
2. Chunks on two sides of a face edge share their border levels, so no crack shows; skirts
   hang toward the centre.
3. The water look of WLD-5 and foam, depth and flow colour work unchanged.
4. Rebuilt only where levels changed, as on flat ground.

**Cost.** What a flat surface of the same cells costs, within 10%, measured on the scale
scene.

**Done when.** A lake across a face edge and a river through a corner draw without a seam
(reference images at view scale 1 and from orbit); a flat surface's images unchanged; the
render budget on the scale scene; a stability mode.

**Not in this package.** Waves on a round sea.

## REN-20 Clouds from a round world's weather

- Status (REN-20): done 2026-12-17, PR 500, level usable
- Proof (REN-20): `cargo test -p engine-render --test world_clouds` (each world's far cells are its own weather as `weather_read` reads it, rings included; rings across a face edge equal the border cells of the face beyond, so the blend has no seam; references from orbit and the ground; the moon's layer draws its own); `--test clouds_above` unchanged; precipitation unit test (rain along the local down). Example world-clouds, stability mode render-3d-world-clouds. Decision 0654.
- Unchecked (REN-20): GPU cost judged on a software GPU only; at most two worlds; the drop box round the eye is offset along Y, not the local up.
- Tier: Opus. Size: M. Wave: 2. Escalate before changing a flat cloud layer's image.
- Needs: PHY-15 (world weather), REN-14, REN-16.
- Unlocks: weather that a planet's player sees.
- Decisions: 0654.
- Touches: `crates/engine-render/src/clouds.rs`, `crates/engine-core/src/clouds.rs`,
  `crates/engine-weather/src/globe.rs` (read only).

**Today.** The cloud layer and the shell seen from above read the flat `Weather` resource;
`WorldWeather` on a round world has no drawing.

**Build.**
1. The cloud shell of a round world reads its `WorldWeather` per face: cover and density
   from the face strip at the shell's height, wrapped on the sphere.
2. Seen from the ground and from orbit; a front crossing a face edge has no seam.
3. Two worlds in one scene each draw their own.
4. Rain and snow fall along the local up.

**Cost.** The flat layer's cost within 10% on the scale scene.

**Done when.** Reference images from the ground and from orbit match the world's weather
read with `weather_read`; a front over a face edge draws without a seam; flat images
unchanged; a stability mode.

**Not in this package.** Lightning, storms seen as volumes.

## WLD-21 Far stand-ins seen from the camera, and a bake that keeps what is placed

- Status (WLD-21): done 2026-12-17, PR 501, level usable
- Proof (WLD-21): `cargo test -p engine-cli --test far_views_round a_camera_away_from_the_anchor_sees_no_holes` (cameras at, 1 km and 8 km from the anchor: every cell within 12 km covered; reference `far-views-round-away`); `cargo test -p engine-cells --test cells a_bake_keeps_cameras_and_placed_entities_where_they_are`. Decision 0762.
- Unchecked (WLD-21): picking already used the drawing eye (the spike's camera went into a cell); a frame with two views picks for the first camera only.
- Tier: Opus. Size: S. Wave: 2.
- Needs: WLD-13 and its round part (decision 0756).
- No decision number is set aside: a real choice takes the next free number from 0705.
- Touches: `crates/engine-cells/src/far_draw.rs`, the cut in `world_cells_bake`.

**Today.** Far stand-ins of a round world are skipped by the horizon of the stream anchor,
not of the camera that draws, so a camera away from the anchor sees holes or too much; and
a bake moves cameras and placed entities into cells.

**Build.** The horizon test and distance use the drawing camera's eye (each eye in a
headset). The bake keeps cameras, and entities the game marks as placed, in the main scene.

**Done when.** A camera 1 km from the anchor sees the same stand-ins as one at it (a
reference image); a baked scene keeps its camera and placed entities where they were; flat
images unchanged.

## ANI-11 Image cards for a crowd on a round world

- Status (ANI-11): done 2026-12-17, PR 504, level usable
- Proof (ANI-11): `cargo test -p engine-cli --test animation a_round_world_crowd_draws_far_rows_as_cards_from_the_ground_and_from_above` (scene `round-world-scale/crowd-cards`, 2,000 knights 40 degrees from the pole: 88,736 triangles from a hill and 58,528 from above with cards, against 4,346,736 and 4,316,528 with the far mesh; references `round-crowd-cards-ground`, `round-crowd-cards-above`); `--test animation far_crowd_cards_seen_from_above_look_like_the_far_meshes` (35 and 65 degrees: 15.9 % and 8.4 % of pixels differ from the meshes, level cards only 25.3 % and 15.7 %); `cargo test -p engine-nav --test round_world_scale drawn_copies_stand_on_the_way_out_and_face_where_they_walk`; `cargo test -p engine-assets --lib crowd`. Stability mode round-world-crowd-cards. Decision 0763.
- Unchecked (ANI-11): the spike's own bake was not seen: with the engine's knight cards engage, so its atlas most likely did not fit (now reported by `anim_bake_crowd` `no_cards` and the `render.crowd_cards` warning, and many-clip bakes fall back to fewer frames); copies in scene files cannot set `up` (hooks only); the high sheet triples a bake's atlas memory (knight 45 MiB).
- Tier: Opus. Size: S. Wave: 2.
- Needs: ANI-10, PHY-15.
- No decision number is set aside: a real choice takes the next free number from 0705.
- Touches: `crates/engine-anim` (the card atlas), the crowd draw.

**Today.** On the scale scene 2,000 rows drew about 3.9 million triangles in every view:
the image cards did not engage. Unknown whether the atlas did not fit or cards misbehave on
a round world (ANI-10 lists cameras high above a crowd as unchecked).

**Build.** Find which; fix it. A card faces the camera about the row's local up. An atlas
that does not fit says so in `anim_bake_crowd` and in a warning at load.

**Done when.** On the scale scene far rows draw as cards (triangles per view stated, under
a tenth of today's), with a reference image from the ground and from above.

## TLS-17 One-time heap growth with streamed tiles

- Status (TLS-17): done 2026-12-17, PR 506, level usable
- Proof (TLS-17): stability mode `round-world-tour` (anchor round a great circle across four faces; heap flat at the loaded tiles, about 1.25 MiB a tile; 8.25 MiB fast-run growth, tick p99 4.6 ms, was 11.9); `cargo test -p engine-nav --test round_world_scale` (`a_restore_while_tiles_stream_runs_on_like_the_original`, hill read as one cell). Decision 0765: no growth found; three faults fixed (a restore reported its tiles as changed, a restored round surface dropped ground changes, streaming changed round cells and rebuilt every flow field).
- Unchecked (TLS-17): the spike's 128 MiB was not reproduced on this engine; it matches a loaded set that grows after warm-up (about 1.25 MiB a tile here), so check the game's reach and tile size.
- Tier: Opus. Size: S. Wave: 2.
- Needs: WLD-9.
- No decision number is set aside: a real choice takes the next free number from 0705.
- Touches: the stability suite, the terrain tile cache.

**Today.** The heap grows once by about 128 MiB after warm-up with streamed tiles, then
stays flat, and the stability suite's 32 MiB growth rule flags it.

**Build.** Find what grows (a cache filling to its bound, a buffer sized once). If it is a
bound, state it, size it from the scene and fill it during warm-up; if it is not, fix it.
The growth rule stays as it is.

**Done when.** The scale scene's stability mode passes the 32 MiB rule over a long run with
the anchor moving across face edges.

## DOC-8 The scene folder and the file layer in engine-sdk

- Status (DOC-8): done 2026-12-17, PR 494, level usable
- Proof (DOC-8): `cargo test -p engine-sdk` (surface equals `RUST_SURFACE`; `--test files`: a table read loose, from a mounted pack, then replaced by a mod, with its origin; crate doc example compiles). Adds `SceneDir`, `read_file`, `read_file_to_string`, `file_exists`, `file_origin`, `FileOrigin`.
- Unchecked (DOC-8): no release tag includes engine-sdk yet; read from a game's own module only in tests.
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: DOC-3, AST-12, SHP-11.
- No decision number is set aside: a real choice takes the next free number from 0705.
- Touches: `crates/engine-sdk/src/lib.rs`, `docs/ai/reference/surface.txt`.

**Today.** A game on engine-sdk cannot find its scene folder (`SceneDir`) or read through
the engine's file layer (`engine_host::files`), so its data tables skip the pack layers and
mods do not reach them.

**Build.** Offer `SceneDir` and the file layer's reads (`read`, `read_to_string`, `exists`,
`which`) through engine-sdk with docs, and an example module that loads a table from a
packed game and from a mod.

**Done when.** The example reads its table loose, packed and replaced by a mod; the surface
test and its listing agree.
