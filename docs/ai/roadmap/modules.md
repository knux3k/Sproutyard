# Roadmap: optional world modules, how they fit together

Part of [ROADMAP.md](../ROADMAP.md). Written 2026-12-06 by the third plan refresh (decision
0333). This page holds no packages. It reviews ten capabilities that large simulated worlds
need (many kinds of game: strategy, building, survival, open worlds), says which package
owns each part, fixes the seams between them and with the fluid packages (PHY-5 and PHY-7
to PHY-12, decision 0719), and gives the order. A thread doing one of these packages reads
"Rules for these modules" and its own row of "Seams" here, besides its package. The fourth
refresh (decision 0334) added the section "Fourth refresh" and answered open question 1.

## Rules for these modules

They add to "Rules every package follows" in ROADMAP.md.

- Optional and free when off. Each is a crate of its own behind a cargo feature of the
  agent crate, as physics, navigation and saves are, or a component set inside such a
  crate. A scene without its component or resource runs no system of it, allocates
  nothing for it, and hashes and draws as before. A game that leaves the feature out of
  its build does not compile the crate.
- In the fixed step. State is components and resources, so it is hashed, saved, restored
  and sent to late joiners. Numbers that build up over time (heights, volumes, weather
  cells, crowd positions on a grid) are integers. Work is divided by counts and ticks,
  never by measured time (CORE-10).
- Mechanism only. A module stores and moves quantities and tells the game what happened.
  What rain does, what a villager wants, what a material is worth are the game's:
  numbers the game gives are stored and handed back, never interpreted.
- One module never depends on another's crate. They meet through hook resources in core
  (the pattern is `TileAccess` in `crates/engine-core/src/module.rs`): the first
  package to land adds the hook, the other fills or reads it, and each runs without the
  other.
- Position-based detail comes from simulation anchors (WLD-11), never from the camera, so
  two machines do the same work.
- Every package states its cost and how it grows, under "Cost", and proves it with a
  budget line. The tightest case is a headset: 11.1 ms a frame for both eyes
  (PERFORMANCE.md). The targets in the packages are aims set by this plan, not
  measurements; the package measures and corrects them.

## Review: what the roadmap had, what was missing

| Capability | Already on main | Open packages that cover part | Missing, and where it goes |
| --- | --- | --- | --- |
| 1 Terrain that is dug, painted and streamed | height field colliders (PHY-4); meshes from game code | WLD-3: one terrain image, four layers, sculpt and paint operations | Edits as hashed simulation state and the ground seam: WLD-3 grows. Tiles, streaming, per-tile saves: new WLD-9 |
| 2 Large worlds | detail levels per model and culling (decision 0080); added scenes (CORE-5) | FRM-5, FRM-6 (frame cost); AST-8 (loading off the frame) | Loading by position: new WLD-11. Exact positions far out and views at any scale: new WLD-12. Far stand-ins: new WLD-13 |
| 3 Crowds | 1,000 agents on flat and round worlds, rebake of a region (NAV-1, NAV-3) | NAV-4 (passing), NAV-2 (costs, links) | Thousands as arrays with shared routes and bands: new NAV-5. Routes that follow dug ground: new NAV-6. Drawing them: new ANI-8 |
| 4 Hands | pointer and screen rays (INP-2); grab, hold, throw, haptics for tracked controllers only | XR-3 (hand joints, poking UI, climbing); INP-4 (pads) | One interface for mouse, pad and tracked hands: new INP-6. XR-3 builds on it |
| 5 Animation graphs and procedural motion | graphs, blend spaces, layers (ANI-2) | ANI-3 (events, root motion), ANI-4 (IK, look-at), ANI-6 (ragdolls, springy bones) | Finger poses by grip, reacting layers: new ANI-9. ANI-4 unchanged, started sooner |
| 6 Saving the whole simulation | versioned saves with migrations, crash-safe replace with a backup, autosave, off-tick writes (decision 0076); scripts load saves (SCR-7); crash folders that replay (SHP-2); state diff (TLS-5); determinism on every axis (TLS-12) | NET-6 (replay files), NET-8 (desync reports), DOC-2 (project migrations) | Saves in parts for large worlds: new SHP-10. Long replays with a way in at the middle, and a report without a crash: new NET-10 |
| 7 Mods | sandboxed scripts, settings | SHP-7 (layered folders, session hash) | SHP-7 waited for the whole pack format: its file layer is taken out as new AST-15. Checks, load order, data patches, conflict report: new SHP-11 |
| 8 Time and scheduling | pause, speed 0.05 to 8, game time for timers (CORE-1) | none | Slow systems in slices on a budget: new CORE-10. A paused world with live hands, speed to 64: new CORE-11 |
| 9 Weather and atmosphere | sky, sun and moon by time of day (REN-8), fog with height (REN-10) | KIT-17 (a day clock kit), WLD-4 (grass sway), PHY-7 (`Wind`) | A weather field in the simulation: new WLD-14. Clouds, rain and snow drawn: new REN-14 |
| 10 Spatial sound | distance falloff, panning, rear muffle, Doppler, voice limits, buses (AUD-2, AUD-3) | AUD-4 (reverb zones, occlusion) | Thousands of sources, grouped emitters: new AUD-8. Direction round the head for headsets: new AUD-9 |

Scope that grew: WLD-3 (build steps 5 and 6), XR-3 (needs INP-6), SHP-7 (needs AST-15,
not AST-12), AST-12 (needs AST-15). Nineteen new packages. Nothing was dropped.

## Seams

What each new or changed module offers and what it needs. Operations are also MCP tools;
every query is bounded. Formats are files of their own with a version, frozen by TLS-9's
fixtures when they land.

| Module (package) | Operations | Queries for game code | Data | Needs from others |
| --- | --- | --- | --- | --- |
| Terrain (WLD-3, WLD-9) | `terrain_create`, `terrain_sculpt`, `terrain_paint`, `terrain_sample`, `terrain_tiles_create`, `terrain_tiles_info` | height, normal and layer at a point; the ground seam (rectangle read in mm, versions, changed rectangles, per-layer game numbers); edit from code | `Terrain` or `TerrainTiles` in the scene; a tile folder; edited tiles in the save | loaded cells (WLD-11); noise (CORE-8); height field collider (PHY-4) |
| World cells (WLD-11) | `world_cells_info`, `world_cells_bake` | is a cell live; which band is a point in; events on live and leave | `StreamAnchor`, `WorldCells` in the scene; one scene file per cell | added scenes (CORE-5); file layer (AST-15) and loading off the frame (AST-8) |
| Precision and scale (WLD-12) | none new: every operation that takes a position also takes a cell | relative vector between two entities; convert to and from cell and offset | `CellPosition`, `ViewScale` | WLD-11's cell size |
| Far views (WLD-13) | part of `world_cells_bake` | none: presentation | stand-in meshes beside cell files | WLD-11; terrain tiles for ground |
| Crowds (NAV-5, NAV-6, ANI-8) | `crowd_add`, `crowd_goal`, `crowd_info`, `anim_bake_crowd` | counts per cell and goal; an agent's row; take out and put back as an entity; events arrived and blocked | `Crowd`, `CrowdDraw` in the scene; a pose image per model | navigation areas (NAV-1, NAV-4); ground seam (terrain); bands (WLD-11); slices (CORE-10) |
| Hands (INP-6, ANI-9) | `hand_state`; scripted hand steps in `input_script` | what a hand points at and holds; grab and release from code; feedback events | `Hand`, `Grabbable`, `Held`, `HandPose` in the scene; hand input in recordings | pointer (INP-2), pads (INP-4), tracked poses (headset module); ray hook answers from terrain, crowds, fluids; IK (ANI-4) |
| Saves in parts, replays (SHP-10, NET-10) | the existing save operations; `report_capture` | slot list as today; parts are invisible to game code | a save folder: manifest and parts; replay file with snapshots | each large module's part interface |
| Mods (AST-15, SHP-7, SHP-11) | `mods_list`, `mods_order`, `mods_check` | active packs; which pack a file or row came from | pack manifest, patch files; pack set in saves and session hash | file layer; script check (SCR-4); validation |
| Time (CORE-10, CORE-11) | `time_info`; slow systems listed in `observe_stats` | register a slow system; `engine.everySliced`; asked and reached speed | `SlowSystems`, `TimeLimits`; cursors in the state | CORE-1 |
| Weather (WLD-14, REN-14) | `weather_sample`, `weather_read`, `weather_set` | point and rectangle reads; threshold events | `Weather` and its grid in the scene and save; `Clouds`, `Precipitation` | slices (CORE-10); `Wind` (PHY-7); noise (CORE-8); sky (REN-8) |
| Sound (AUD-8, AUD-9) | counts in `audio_mix` | none new | `SoundField`, `SoundHead` | counts per cell from crowds and weather; occlusion (AUD-4); head pose |

### With the fluid packages

Agreed with the thread that owns them on 2026-12-06; the fluid design is decision 0719.

- Fluids read ground through the ground seam and never write it. Heights are whole
  millimetres. The read is a rectangle at the reader's cell size (the fluid grid reads
  0.5 m and 8 m), so a terrain tile's side is a whole multiple of 8 m. Erosion and
  silting are PHY-19 and PHY-20 (decision 0800): fluid writes ground only through a bulk
  seam, only in a scene that opts in, at rates the game gives.
- When a terrain tile unloads, fluid on it freezes with its volume kept, and thaws when
  the tile is live again. Fine fluid tiles follow `FluidFocus` entities; a game usually
  puts one on the entity that carries a `StreamAnchor`.
- Soaking: terrain stores the game's per-layer numbers; the game turns them into fluid
  sinks. Neither module interprets them. With ground water (WLD-25) the engine soaks and
  seeps by itself at the rates those numbers name.
- Rain: `weather_read` gives an integer rate per coarse cell through the same kind of
  rectangle read. The game turns it into fluid sources. Weather adds no water itself,
  except in the counted mode of WLD-23, where rain is the air's own water given to the fluid.
- Wind: `Wind` lives in core (PHY-7). Weather writes the global `Wind`; airborne
  quantities (PHY-12) read per-cell wind from the weather field when there is one, else
  the global `Wind`. `WindZone` stays in physics and pushes bodies only.
- Hands: a ray from a hand reports fluid as a target kind, so a game can scoop or pour;
  bodies in fluid are PHY-11.
- Crowds: a game may raise the step cost of flooded cells from fluid depth (NAV-2's
  costs, read through NAV-6's rebake); crowds do not read fluids themselves.
- Fluid surface drawing is WLD-10; water looks (WLD-5) and clouds and rain (REN-14) are
  separate passes that share only `Wind`.

## Order

What must exist before what. A row may start when the rows it names are on main; packages
in one row do not wait for each other.

| Step | Packages | Waits for |
| --- | --- | --- |
| 0, on main | CORE-1, CORE-5, INP-2, ANI-1, ANI-2, REN-8, REN-10, PHY-4, NAV-1, NAV-3, AUD-2, AUD-3, SCR-7, SHP-2, TLS-5, TLS-12, the save crate | - |
| 1 | CORE-8, CORE-10, CORE-11, AST-15, WLD-11, INP-6, ANI-4, ANI-8, NAV-4, NAV-2, AUD-8, AUD-4, AUD-9, NET-6, PHY-5, PHY-7 | step 0 only |
| 2 | WLD-3 (CORE-8); WLD-12 (WLD-11); WLD-14 (CORE-10, PHY-7, CORE-8); SHP-10 (its cell parts: WLD-11); SHP-7 (AST-15); ANI-9 (ANI-4, INP-6); XR-3 (INP-6, ANI-4); NET-10 (NET-6); NAV-5 (NAV-4, CORE-10, ANI-8) | step 1 |
| 3 | WLD-9 (WLD-3, WLD-11); PHY-10 (WLD-3's seam, PHY-5); NAV-6 (WLD-3); REN-14 (WLD-14); SHP-11 (SHP-7); PHY-12 with weather wind (WLD-14); WLD-4 (WLD-3) | step 2 |
| 4 | WLD-13 (WLD-9 for ground); NAV-6 over tiles (WLD-9); WLD-5 and WLD-10 (fluid looks); AST-12 (AST-15, AST-6, AST-7) | step 3 |

The longest chain is CORE-8, WLD-3, WLD-9, WLD-13. Terrain is on it and so is the fluid
coupling, so CORE-8 and WLD-3 start first.

## Fourth refresh: round worlds, and worlds shaped by hand

Written 2026-12-11 (decision 0334). Most of the ten capabilities above are on main. Read
against two kinds of game that lean on them hardest (a world a player shapes by hand, and a
large factory game played in a headset), eleven gaps were left. The rules at the top of this
page hold for each. A thread doing one of these packages reads those rules and its row of
"Seams added".

| Gap | On main | Package |
| --- | --- | --- |
| Terrain, cells and exact positions on a round world | flat tiles, cells and `CellPosition`; point gravity and navigation on a sphere; the design (decision 0447) | WLD-15 |
| Fluids, weather and crowd bands across the faces; more than one world in a scene | flat fields that end at an edge; one `Weather` per scene | PHY-15 |
| Amounts in the ground (deposits, soil water, snow) | heights, four layers, numbers per layer | WLD-16 |
| Plants and rocks that are taken, felled, planted and grown | scatter computed from a seed, nothing stored per copy | WLD-17 |
| A whole world from one seed file | separate recipes for terrain noise, weather and scatter | WLD-18 |
| What a hand is doing (press, stroke, scoop, strike and more) from any device | point, grab, carry and throw (INP-6); finger poses (ANI-9) | INP-7 |
| Things built in stages that break into pieces | whole bodies; compound colliders (PHY-4) | PHY-16 |
| Many workers with needs, jobs and hauling | crowd rows with numbers the game owns (NAV-5); slow systems (CORE-10) | KIT-20 |
| Game shaders: cut-out shadows, data images, sorted blending, smaller image levels, a choice of tone curve | the limits list in SHADERS.md | REN-15 |
| Weather seen from above | REN-14 (open) draws it from below | REN-16 |
| Looking at, comparing and judging a model without building a scene | `asset_info`, `asset_check` (AST-7) | AST-16 |

### Seams added

| Module (package) | Operations | Queries for game code | Data | Needs from others |
| --- | --- | --- | --- | --- |
| Round worlds (WLD-15, PHY-15) | a face wherever a cell is taken; `terrain_tiles_info` and `world_cells_info` per face | the edge table in core: the neighbour cell and the quarter turn across a face edge | `RoundWorld` on the planet entity; tiles and cells per face | tiles (WLD-9), cells (WLD-11), exact positions (WLD-12); fluids, weather and crowds read the edge table and run without it on flat worlds |
| Ground stores (WLD-16) | `terrain_store_read`, `terrain_store_edit`, `terrain_store_info` | take, give and move with exact counts; a rectangle read through the ground seam; threshold events | `GroundStores` beside the terrain; amounts in tiles and in save parts | tiles (WLD-9); slices (CORE-10); parts (SHP-10); the exchange with fluids (PHY-10) |
| Scatter as state (WLD-17) | `scatter_take`, `scatter_put`, `scatter_find`, `scatter_count`, `scatter_set_stage` | a copy as a row with an id that lasts; take out and put back as an entity | `ScatterState` beside `Scatter` | scatter (WLD-4); the ray hook for hands (INP-6); parts (SHP-10) |
| World recipes (WLD-18) | `world_recipe_preview`, `world_recipe_check` | `ClimateAccess` (core): weather and scatter ask the climate; terrain and stores read the recipe | a recipe file with a version; its hash in the scene and the save | terrain (WLD-9), scatter (WLD-4), weather (WLD-14), ground stores (WLD-16) |
| Gestures (INP-7) | gestures in `hand_state`; gesture steps in `input_script` | `HandGesture` events; grip bands; templates a game adds | nothing new in recordings: gestures are worked out from recorded hand input | hands (INP-6); poses (ANI-9); tracked joints (XR-3) |
| Structures (PHY-16) | `structure_set_stage`, `structure_break`, `structure_info` | events: piece added, piece freed, fallen | `Structure` in the scene; freed pieces as bodies | compound colliders (PHY-4); bodies in fluid (PHY-11) |

REN-15, REN-16, AST-16 and KIT-20 add no seam between modules: the first three follow their
area rules, the kit follows the kits page.

### Order added

| Step | Packages | Waits for |
| --- | --- | --- |
| 5 | WLD-15 (WLD-9, WLD-11, WLD-12); WLD-16 (WLD-9, SHP-10, PHY-10); WLD-17 (WLD-4, SHP-10); INP-7 (INP-6, ANI-9); PHY-16 (PHY-4, PHY-11); KIT-20 (NAV-5, CORE-10); REN-15; AST-16 (AST-7) | all on main on 2026-12-11 |
| 6 | PHY-15 (WLD-15); WLD-18 (WLD-16; WLD-15 for a round world); REN-16 (REN-14) | step 5, and REN-14 |

The longest new chain is WLD-15, then PHY-15: round ground first.

## Fifth refresh: round worlds that match flat lands

Decision 0335 added nine packages on [round-worlds.md](round-worlds.md) for what a game found
working on flat land and not on a round world (crowds on round ground, fine water, ground for
unloaded tiles, water and clouds drawn, far views, crowd cards, heap growth, the SDK's file
layer). They add one seam: the terrain tells the ground seam its face side, so readers map a
point on the sphere to the strip without knowing the tiles.

## Open questions for the owner

Each has the default the packages are written for. An answer that differs changes the
package named, by a refresh or an open question under it.

| # | Question | Default |
| --- | --- | --- |
| 1 | Is the large world flat, or a round planet you can stand anywhere on? | Answered 2026-12-11: round as well. Flat tiles stay the default and the cheaper path, to about 1,000 km a side; round terrain, designed in WLD-12, is built by WLD-15, and fluids, weather and crowds on it by PHY-15 |
| 2 | Far from every anchor, does anything move? | Rigid bodies sleep outside anchors; grid modules (terrain, fluids, weather, crowds in far bands) keep running wherever cells are loaded, in slices. A game keeps a town live by putting an anchor on it |
| 3 | Terrain with caves and overhangs? | No: heights only, with tunnels as separate meshes. Volume terrain would be a different, costlier module |
| 4 | Crowd members as full entities? | No: rows in arrays, with one taken out as an entity while a hand or a script needs it |
| 5 | What may a mod hold? | Answered 2026-12-06: data, scenes, art, sandboxed scripts and sandboxed WebAssembly modules (no file or network access, deterministic). Never native code (SHP-7, SHP-11) |
| 6 | Sound round the head from a head model or a measured set? | A head model: nothing to license, good enough to tell up from down; a measured set can replace it later |
| 7 | Top fast-forward speed? | 64, dropping smoothly when the machine cannot keep up |
| 8 | How much of the eight places do these packages take? | Four, so kits and templates keep moving; terrain and world cells first |
