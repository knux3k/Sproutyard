# Roadmap: physics and navigation (PHY, NAV)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers: PHY 0470 to 0484 (no spare); NAV 0485 to 0494
(no spare).

## Area rules

- Physics is Rapier with `enhanced-determinism` (decision 0310). Every new feature keeps
  "same scene, seed, ticks and input give the same hash" on Windows and Linux; say in the
  decision which Rapier feature it uses and why it is deterministic.
- Do not add a field to `CharacterController`, `Collider`, `RigidBody` or another existing
  component: it changes the pinned hash of every scene that uses the component. Add a new
  optional component whose absence means today's behaviour.
- Physics code lives in `crates/engine-physics/src/backend.rs` (the Rapier world),
  `crates/engine-physics/src/components.rs` (scene types) and
  `crates/engine-physics/src/game.rs` (bodies and queries for game code). The same source
  builds 2D and 3D through `crates/engine-physics/src/dims.rs`; test both.
- Results that scripts or operations see are ordered (by distance, then scene id).
- The proof games' hashes are pinned: prove a feature on a variant scene.
- Budgets: a new per-tick cost gets a line in `crates/engine-cli/tests/engine_budgets.rs`
  and a stability mode.

## PHY-1 Characters: moving platforms, steps and slopes

- Status (PHY-1): done 2026-12-02, PR 125, level usable
- Proof (PHY-1): `cargo test -p engine-physics --test moving_platforms` (lift, ferry, turntable, dead stop, 2D, round world: rider within 1 cm over 600 ticks; jump arc with and without kept velocity; 0.3 m step climbs 0.25, refuses 0.4); `--test moving_platforms` in engine-cli runs `examples/moving-platforms.test.json` (script-moved platforms, no `slipped` event, hash pinned). Drift hash and proof games unchanged. Cloud Linux, 4 cores.
- Unchecked (PHY-1): Windows hash of the new scene (CI); played by hand; dynamic ground turning a rider.
- Tier: Opus. Size: M. Wave: 0.
- Needs: none. Unlocks: AI-6 platformer templates, WLD-2 examples.
- Decisions: 0470, 0471.
- Touches: `crates/engine-physics/src/backend.rs` (the character step),
  `crates/engine-physics/src/components.rs`.

**Why.** A character standing on a moving platform is not carried; the platform slides out
from under it (gap G7), and one that is pushed sideways keeps a drift (gap G11). Lifts,
ferries and trains are in every platformer. Steps and slope limits are missing too.

**Today.** The character step builds `KinematicCharacterController::default()` every tick
and calls `move_shape`. It knows `grounded` but not what it stands on. No step-up, no slope
settings, no snap distance can be set from a scene.

**Build.**
1. New optional component `CharacterOptions { ride_platforms, keep_platform_velocity,
   step_height, step_min_width, max_climb_slope, min_slide_slope, snap_distance }`. Absent
   means exactly today's behaviour.
2. Ground tracking: from the collisions `move_shape` reports, find the collider under the
   character, its body and that body's velocity at the contact point (linear plus turning).
   Write it to a new state component `CharacterGround { entity, velocity }` (written by
   physics, hashed).
3. With `ride_platforms`, add the ground's velocity times `dt` to the wanted movement, and
   turn the character with a turning platform. Order matters: kinematic platforms must have
   their next pose set before characters move in the same tick.
4. On leaving the ground (jump or walking off), `keep_platform_velocity` decides whether
   the platform's horizontal velocity carries into the air.
5. The other fields map to the Rapier controller's autostep, slope and snap settings.
6. The same for 2D and for `PlanetCharacter` (up follows gravity).

**Done when.**
- Variant scenes: a lift, a ferry moving sideways, a turntable, a platform moved by a
  script through `Transform`, and a platform that stops suddenly. Scenario tests assert the
  character's position relative to the platform stays within 1 cm for 600 ticks, and the
  jump arc with and without kept velocity.
- A stair scene: `step_height` 0.3 climbs 0.25 m steps and refuses 0.4 m ones.
- Scenes without `CharacterOptions` keep their hashes (the proof games test passes).
- Stability mode `moving-platforms`; reference docs regenerated; `sproutyard-build-scene`
  names the component.

**Not in this package.** One-way platforms (PHY-2). Feel options such as late-jump grace
(a kit, AI-5).

## PHY-2 One-way platforms

- Status (PHY-2): done 2026-12-02, PR 170, level usable
- Proof (PHY-2): `cargo test -p engine-physics --test one_way` (2D and 3D: jump up through, stand 120 ticks, drop to the floor; boxes thrown up rest on top; a one-way game body; 100 bodies and characters over 10,000 ticks: two runs and a half-way restore give one hash); `--test one_way_platforms` in engine-cli runs `examples/one-way-platforms.test.json` (hash pinned); tilemap test `one_way_cells_are_passed_from_below_and_landed_on`. Drift hash and proof games unchanged. Cloud Linux, 4 cores.
- Unchecked (PHY-2): Windows hash of the new scene (CI); played by hand; tilted or moving one-way platforms.
- Tier: Opus. Size: S. Wave: 1.
- Needs: PHY-1 merged (same function).
- Decisions: 0472.
- Touches: `crates/engine-physics/src/backend.rs`, `crates/engine-physics/src/components.rs`.

**Build.** New optional component `OneWay { direction }` beside a `Collider`: characters and
dynamic bodies pass through from behind and land on it from the front; a character can drop
through on request (`OneWayDrop { action, drop, dropping }`; game bodies:
`set_body_one_way`). Tile maps (TWO-1)
map their one-way palette flag to it.

**Done when.** 2D and 3D scenario tests: jump up through, stand, drop through, and a
dynamic box that rests on top; deterministic over 10,000 ticks with 100 bodies.

## PHY-3 Vehicles

- Status (PHY-3): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: none.
- Decisions: 0473, 0474.
- Touches: `crates/engine-physics/src/backend.rs`, new components file.

**Why.** The racing proof game drives a character controller shaped like a car. Real wheels,
suspension and grip need a vehicle model.

**Build.** Components `Vehicle { wheels, engine_force, brake_force, max_steer, actions }` on
a dynamic body (ray-cast wheels with suspension, friction and steering from Rapier's vehicle
controller) and `VehicleInput` for AI drivers, wheel poses written to child entities for
drawing. 3D only.

**Done when.** A variant of the racing game with a `Vehicle` car completes laps in a
scenario test; suspension settles on a slope without drift; 50 vehicles meet a budget; the
run is hash-stable across Windows and Linux in CI.

## PHY-4 More collider shapes

- Status (PHY-4): done 2026-12-06, PR 231, level usable
- Proof (PHY-4): `cargo test -p engine-physics --test collider_shapes` (17: five-part table lands on its legs, weighs the sum, 2D, restore, run-time relinking; offset box 3D/2D, turned offset, offset character; height field axes, valley 3D/2D, game-mesh rebuild; U-shaped `ConvexParts` keeps its hollow, lands on a height field, pinned hash; queries take both shapes); `--test compound_shapes` in engine-cli pins `examples/compound-shapes.test.json`. Drift hash and old scenes unchanged. Cloud Linux, 4 cores.
- Unchecked (PHY-4): the convex split's hash on Windows (full suite after merge; decision 0476 says what follows if it differs); AST-5 collider naming not built.
- Tier: Opus. Size: M. Wave: 2.
- Needs: none. Unlocks: WLD-3, AST-5 (collider naming on import).
- Decisions: 0475, 0476.
- Touches: `crates/engine-physics/src/components.rs`, `crates/engine-physics/src/backend.rs`.

**Today.** `ColliderShape` has `Cuboid`, `RoundCuboid`, `Ball`, `Capsule`, `Cylinder`,
`ConvexHull` and `TriMesh`. One collider per body, centred on the entity.

**Build.**
1. Child colliders: a `Collider` on an entity whose `ChildOf` chain reaches a `RigidBody`
   joins that body at its local placement (a compound body), instead of being a second
   fixed body. Define what happens when the link changes at run time.
2. `ColliderOffset { translation, rotation }` for a collider that is not centred.
3. Shape `HeightField { heights, size }` (rows from an image or a game array) for terrain.
4. Shape `ConvexParts { model, max_parts }`: split a concave model into convex pieces at
   load, cached by content hash, for dynamic bodies. Check the split is the same on every
   platform before relying on it; if not, do the split in an offline operation and store it.

**Done when.** Each shape has drop, ray and overlap tests in 3D (and 2D where it exists);
a table made of five child colliders behaves as one body; shapes appear in `observe_overlap`
and `observe_shape_cast` inputs; old scenes keep their hashes.

## PHY-5 Fluid grid: an optional module of integer columns

- Status (PHY-5): done 2026-12-07, PR 267, level usable
- Proof (PHY-5): crate `engine-fluid`, feature `fluid` (on in the CLI), three `fluid_*`
  operations, five script calls, example `fluid-valley`, decision 0477; `cargo test -p engine-fluid` (ledger over 10,000 ticks, U-tube within 1 mm,
  dam break, oil above water, 1 and 4 threads and save-load-continue, still lake 0 chunks,
  sleep equals stepping everything); stability mode `fluid-valley`; budget `fluid_budgets`
  (moving 256 x 256 3.3 ms, still 0.004 ms on 4 cores).
- Unchecked (PHY-5): budgets on a hardware desktop; not drawn yet (WLD-10). The dam-break
  front ran at about 60% of Ritter's (decision 0477) until PHY-13 (decision 0468).
- Tier: Opus. Size: L. Wave: 2.
- Needs: none. Unlocks: PHY-8, PHY-9, PHY-10, PHY-11, PHY-12, PHY-13, WLD-10.
- Decisions: 0477.
- Touches: a new crate `engine-fluid`, the agent crate's new `fluid.rs`,
  one feature line in `crates/engine-agent/Cargo.toml` and one in `engine.rs`, hooks in
  `crates/engine-core/src/module.rs` (`FluidAccess`, `BeforeExtract`), the script host
  (`engine.fluid*` calls).

**Why.** A game wants water (and lava, oil) that flows over the world, fills holes and
floods, conserved and deterministic, and other games want to pay nothing for it. The design
is decision 0719: read it first; this package builds its core at one scale.

**Build.**
1. The crate and an agent feature `fluid` that is not in the default list. A scene without
   a `FluidField` inserts nothing and runs no step: all pinned hashes stay.
2. A types file (`"format": 1`; per type `density`, `viscosity`, `rest_depth`, `color`;
   unknown keys refused with a stable code naming the file), loaded at init and on reload.
3. Component `FluidField { types, cells, cell_mm, ground, edges, every, chunks }` on an
   entity whose `Transform` places the grid in the XZ plane: ground flat, from a height
   image, or from the core ground hook when one is present (PHY-10 fills it); per-chunk
   state strings as decision 0719 says (canonical, only changed chunks encoded again).
4. The step in `Stage::Logic`: integer virtual pipes per layer, up to four layers by
   density, outflow cut to what a cell holds, chunks of 32 x 32 on `Jobs`, sleeping chunks.
5. `FluidSource`, `FluidSink`, open edges, and resource `FluidLedger` (only with a field).
6. Operations `fluid_create`, `fluid_edit` (add, remove, fill to a level), `fluid_read`
   (summary, volumes, points; three, not seven, for the listing's size); a core hook for scripts (depth, sample,
   volume, add, remove) and the same as Rust functions.
7. A variant scene (a dam breaks into a valley with a pond of oil on it), a stability mode,
   lines in `engine_budgets`, a page for the build-scene skill, an ARCHITECTURE.md row.

**Done when.** Over 10,000 ticks of random sources, sinks and edits the ledger holds exactly
every tick; a U-tube settles to equal levels within 1 mm; a dam break follows Ritter at three times
(the wave back into the reservoir within 15%, the volume through within 20%, the front
measured and recorded; decision 0477); oil ends above water; the same hash on 1 and
4 job threads and after save, load and continue; a still lake's step costs under 5% of a
moving one; 256 x 256 awake cells of one layer step within the budget the package records;
a build without the feature and scenes without a field keep every pinned hash.

## PHY-6 Tuning and seeing physics

- Status (PHY-6): open
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: TLS-2 (debug draw) for the drawing part.
- Decisions: 0478.
- Touches: `crates/engine-physics/src/components.rs` (a new optional resource),
  `crates/engine-agent/src/observe.rs`.

**Build.** A new optional resource for solver iterations, substeps and sleep thresholds
(not new fields on `PhysicsSettings`); `observe_physics` (bodies awake, islands, contacts,
joints, step time, the ten most expensive bodies); debug shapes for colliders, contacts and
joints through TLS-2; budget tests for 1,000 and 5,000 bodies with the numbers recorded.

**Done when.** The operation's output stays under 2 KB by default; budgets are in
`engine_budgets`; `sproutyard-find-slowdown` names the operation.

**Later, not planned now.** Destruction, soft bodies and cloth.

## PHY-7 Wind and blasts

- Status (PHY-7): open
- Tier: Sonnet. Size: M. Wave: 2. Escalate if a force must be applied inside the solver.
- Needs: none. Unlocks: WLD-4 (its grass reads the same `Wind`), PHY-12.
- Decisions: 0479.
- Touches: `crates/engine-physics/src/planet.rs` (pattern: `SphereFluid`), components,
  a new file in core for `Wind`, script host.

**Build.** Resource `Wind { direction, strength, gustiness }` in core, so physics, scatter,
fluid gases and a weather module read one wind without depending on each other;
`WindZone` volumes in physics that push dynamic bodies by exposed area;
`engine.blast(at, radius, impulse, options)` and the same as an operation input for tests,
applying falloff impulses in id order. Split from PHY-5 by decision 0719.

**Done when.** Wind moves a light box faster than a heavy one by the ratio its area and mass
predict within 5%; a blast moves ten boxes identically in two runs; each has a variant scene
and a stability mode.

## PHY-8 Fluid mixing, dissolved fluids and meetings

- Status (PHY-8): done 2026-12-07, PR 276, level usable
- Proof (PHY-8): decision 0480; `cargo test -p engine-fluid` (`mixing.rs`: 20,000 cm3 of dye
  spilled into a 40 m river stays exact every tick for 10,000 ticks, 10,911 cm3 of it taken
  with the water at the far end (since PHY-13, 15,000 ticks and 5,210 cm3, decision 0468), and the highest share passing 6, 10, 14 and 18 m falls
  0.053, 0.026, 0.023, 0.020; dissolved amounts the same on 1 and 4 threads, asleep or
  awake, and after save, load and continue; meeting events the same in two runs and after a
  load; grid tests for shares and taking); example and stability mode `fluid-spill`.
- Unchecked (PHY-8): drawing tints by dissolved amounts waits for WLD-10 (samples carry
  them); budgets on a hardware desktop.
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-5.
- Decisions: 0480.
- Touches: the `engine-fluid` crate (`types.rs`, `grid.rs`, `codec.rs`, `lib.rs`), the
  agent crate's `fluid.rs` (`fluid_read` gains dissolved shares and `meets`).

**Build.** Types file keys `dissolves_in` (a list of types) and `meet` (pairs of types and
an event name). A dissolving type entering a layer of its carrier becomes a dissolved amount
of that layer (up to two per layer), carried with the flow in proportion, floor; samples
and volumes report it; drawing tints by it. A `meet` pair reports cells where both are
present as `fluid_meet` events (at most 32 a tick, by cell order; as built, once when a
meeting begins) and through `fluid_read` (as built, instead of an operation `fluid_meets`).
The module does nothing else with a meeting: a game decides.

**Done when.** A pollutant spill into a river keeps its volume exactly over 10,000 ticks and
its fraction falls downstream; dissolved amounts survive save and load; meeting events are
the same in two runs; a variant scene and a stability mode.

## PHY-9 Fluid at two scales

- Status (PHY-9): open
- Tier: Opus. Size: L. Wave: 2.
- Needs: PHY-5.
- Decisions: 0481.
- Touches: the `sproutyard-fluid` crate (new files), the agent crate's new `fluid.rs`.

**Build.** Component `FluidFine { ratio, tile_cells, radius, keep_ticks, tiles }` on the
field entity, and `FluidFocus { field, radius }` on any simulated entity (a player
character, a dig site), never the render camera. Fine tiles open around foci with
hysteresis and close after `keep_ticks`; the coarse grid steps every `every` ticks, tiles
every tick; seam exchange, opening by level fill and closing by sum as decision 0719 says.
`fluid_read` lists tiles and answers from the finest grid at a point.

**Done when.** A focus walking through a moving flood for 20,000 ticks keeps the ledger
exact; a wave crossing the seam arrives within 10% of an all-fine run of the same scene;
two foci whose tiles meet share them; hashes equal on 1 and 4 threads and after save and
load mid-flood; the reference size in decision 0719 meets the budget the package records on
the cloud machine (headset hardware unchecked until OWN-1).

## PHY-10 Fluid over changing terrain

- Status (PHY-10): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-5; WLD-3 (the terrain ground seam); PHY-9 for the fine part.
- Decisions: 0482.
- Touches: the `sproutyard-fluid` crate (a new file), the core ground hook (added here if
  terrain has not added it yet), `crates/engine-physics` for the `FluidBlock` probe.

**Build.** Read the ground through the terrain ground seam (integer millimetre heights over
a rectangle at a chosen cell size, a version, this tick's changed rectangles, tile load and
unload); rebuild only changed cells; keep volume above ground, so raised ground lifts water
and a dug hole fills; per coarse cell a short volume-to-level table from fine heights; fluid
on unloaded tiles freezes with them; fixed colliders marked `FluidBlock` are raised ground.

**Done when.** A hole dug in a lake bed fills and the lake drops by the hole's volume over
the lake's area within 1 mm; ground raised under water lifts the surface with the volume
exact; water floods round a block of `FluidBlock` houses; a pond smaller than one coarse
cell holds its fine level within 2 cm; a stability mode that sculpts while water flows.

## PHY-11 Bodies in fluid

- Status (PHY-11): done 2026-12-09, PR 285, level usable
- Proof (PHY-11): decision 0483; `cargo test -p engine-fluid --test bodies` (density 600 in
  a `FluidVolume` sinks 0.587 m of 0.6; 500 in a field 0.5001 of 0.5, level up 13.88 of
  13.89 mm; drop wave 0.128 m; river drift; `FluidIgnore` sinks; save, load, continue
  same bytes; the `fluid-floats` example sorts five densities); stability `fluid-floats`;
  `fluid_body_budgets` 200 crates 1.4-2.1 ms (budget 3).
- Unchecked (PHY-11): bodies in fine tiles (PHY-9); 2D bodies; desktop budgets.
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-5; PHY-9 for bodies in fine tiles.
- Decisions: 0483.
- Touches: `engine-fluid`, core `bodies.rs`, `engine-physics` (probe, `gather`).

**Build.** Floating, drag, displacement, `FluidIgnore`, `FluidSwim`, `FluidVolume`
(decision 0483).

**Done when.** A crate floats at the depth its density predicts within 5% in a field and in
a `FluidVolume`; a float drifts with a river's flow; a dropped box raises the level by its
submerged volume over the area within 2% and makes a wave; two runs give one hash; a
variant scene, a stability mode and a budget for 200 bodies.

## PHY-12 Airborne quantities

- Status (PHY-12): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-5, PHY-7 (`Wind` in core).
- Decisions: 0484.
- Touches: the `sproutyard-fluid` crate (a new file), the agent crate's new `fluid.rs`.

**Build.** Types with `phase: "gas"` (keys `diffusion`, `settle`); component
`FluidAir { gases, chunks }` on the field entity holding per cell the column total of up to
four gases; integer upwind transfer by the wind (a weather field's per-cell wind when one
is present, else the global `Wind`) and diffusion, optional settling toward low ground; the
same sources, sinks, ledger, samples and volumes. Not an atmosphere: no pressure or layers.

**Done when.** The ledger holds exactly with sources and sinks; a plume moves downwind at the
wind speed within 10%; a heavy gas gathers in a valley; one hash on 1 and 4 threads and
after save and load; a stability mode.

## PHY-13 Fluid fronts that carry their momentum

- Status (PHY-13): done 2026-12-09, PR 283, level usable
- Proof (PHY-13): decision 0468; `cargo test -p engine-fluid` (dam-break tenth-depth front
  5.0, 7.4, 9.7 m at 2, 3, 4 s against Ritter's 4.66, 6.99, 9.31; back wave, volume through
  and front held within 10%; inviscid column collapse never deeper than its start over
  20,000 steps; fluid-valley never above its 3.4 m reservoir); `fluid_budgets` moving
  5.0 ms (main 4.4, budget 6).
- Unchecked (PHY-13): first order (the thin tip runs a few percent ahead); desktop budgets.
- Tier: Opus. Size: M. Wave: 2. Escalate if no scheme stays stable in 2D.
- Needs: PHY-5. Best after PHY-8.
- Decisions: 0468.
- Touches: `crates/engine-fluid/src/grid.rs`, `crates/engine-fluid/tests/fluid.rs`.

**Why.** The pipe model of PHY-5 carries no momentum along the flow, so a flood onto dry
ground runs as a short bore at about 60% of Ritter's speed (decision 0477). A flood is a
big moment in a game with a simulated world; its front must run at the right speed.

**Today.** A Stelling and Duinmeijer advection term and a single net flow per face were
tried in PHY-5: the 1D dam break improved, a 2D column collapse blew up (water piling up
metres high). Read decision 0477 first.

**Build.** A momentum term that stays stable in 2D on the integer grid: candidates are a
limited upwind advection with a CFL cap per face, a flux limiter, or a wet/dry front
treatment that hands a newly wet cell the inflow's velocity. Keep exact volume, sleep,
thread-count independence and the carry per face.

**Done when.** The dam-break tenth-depth front is within 10% of Ritter at three times and
the reservoir wave and volume through stay within 10%; a 2D column collapse and the
fluid-valley example stay bounded (no cell deeper than the start) over 20,000 ticks;
a pool still sleeps; every PHY-5 test passes; the moving 256 x 256 budget holds.

## NAV-1 Navigation on flat worlds and in 2D

- Status (NAV-1): done 2026-12-02, PR 132, level usable, TWO-1 tiles pending
- Proof (NAV-1): `cargo test -p engine-nav --test flat` (3D room, 2D map: agents arrive round a wall, capped searches wait in id order, sealed room `Unreachable`, rebake after a wall moves changes only nearby tiles, same hash on 1 and 4 threads and after a snapshot); planet and planet-crowd hashes equal main's; `engine_budgets` `navigation_budgets`: 1,000 agents on 256 x 256 cells 1.0 ms a tick, bake 15 to 36 ms (4 cloud cores); modes nav-room, nav-topdown2d, nav-flat-crowd pass short and long.
- Unchecked (NAV-1): desktop timing; in the 1,000-agent crossing 95% arrive in 200 s, the rest jam in counterflow round pillars (shared steering); a `NavSurface` load probe sees no colliders (decision 0486).
- Tier: Opus. Size: M. Wave: 0.
- Needs: none. Unlocks: AI-5 enemy kits, AI-6 templates, strategy and tower-defence games.
- Decisions: 0485, 0486.
- Touches: `crates/engine-nav/src/grid.rs`, `crates/engine-nav/src/lib.rs`,
  `crates/engine-agent/src/nav.rs`.

**Why.** Path finding exists only for round worlds. Most games are flat, and none of them
can use it; the porting table lists `NavMeshAgent` as a gap.

**Today.** `NavSurface` is "a walkable round world": a cube-sphere cell grid
(`crates/engine-nav/src/grid.rs`) with search (`astar`, `shared`, `smooth`) and steering
written against `Grid`'s functions (`can_step`, `step_cost`, `estimate`, `line_open`,
`cells_within`, `ground`).

**Build.**
1. A second grid shape, a flat rectangle of cells, behind the same `Grid` functions: a
   plain enum inside `Grid`, no trait object. Search and steering stay as they are.
2. New component `NavArea { size, cell, max_grade, step_height, clearance }` on an entity
   whose `Transform` places the rectangle. In 3D it is the XZ plane and ground height comes
   from downward shape casts against colliders; in 2D physics mode it is the XY plane and
   cells are blocked by colliders (and by solid tiles once TWO-1 lands).
3. `NavAgent.surface` may name a `NavArea`; `NavObstacle`, re-baking a region, `nav_path`
   and `nav_agents` work on both kinds. `Direct` drive follows the ground height.
4. One height per cell (no bridges over walkable ground): say so in the component text.

**Done when.**
- A 3D room scene and a 2D top-down scene: agents reach goals around walls, wait in order
  when searches are capped, and report `Unreachable` for a sealed room (scenario tests).
- 1,000 agents on a 256 by 256 area meet the existing navigation budget style; numbers
  recorded.
- Re-baking after an obstacle moves changes only the touched tiles; runs are hash-stable.
- The round-world tests and hashes are unchanged.
- A new skill for flat navigation (or `sproutyard-round-worlds` gains a section and a new
  description within the size limits); stability mode.

## NAV-2 Links, costs, levels and script queries

- Status (NAV-2): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: NAV-1.
- Decisions: 0487, 0488.
- Touches: the navigation crate, script host.

**Build.** `NavLink` (jump, drop, ladder, door: a pair of points with a cost and a state the
game can close); area costs painted by `NavCost` volumes (mud, road); more than one walkable
height per cell for bridges and floors; agent size classes; scripts:
`engine.navPath(surface, from, to)` and `engine.navReachable(...)`, both bounded per tick.

**Done when.** A two-floor scene with a ladder and a closing door passes scenario tests;
costs change the chosen route in a pinned example; script queries are deterministic and
capped by `NavSettings`.

**Later.** Flying and swimming agents in a volume.

## NAV-3 Round worlds see the scene's obstacles

- Status (NAV-3): done 2026-12-02, PR 163, level usable
- Proof (NAV-3): `examples/planet-wall.test.json` (`--test planet_wall`: first routes go round a wall that is only a collider; fails on main, corners 1) and `nav` test `walkers_route_round_a_wall...` (closest 0.30 m, all arrive); modes planet-3d, planet-crowd, planet-wall pass short and long; `navigation_budgets` hold; planet and planet-crowd hashes changed, listed in decision 0489; drift unchanged. Cloud Linux, 4 cores.
- Unchecked (NAV-3): Windows hashes (CI); walls thinner than a cell or lower than `probe` on round worlds.
- Tier: Opus. Size: S. Wave: 1.
- Needs: NAV-1.
- Decisions: 0489.
- Touches: the round-world bake in the navigation crate; the pinned hashes of the planet
  scenes.

**Why.** NAV-1 found that a query made while a scene loads sees no collider: the physics
broad phase is filled by the first step (decision 0486). Flat areas now bake after that
step. A round `NavSurface` still probes at load, so obstacles that are in the scene file are
missing from its grid until something bakes it again.

**Build.** Bake a round surface when a flat area is baked: after the first physics step,
with agents `Waiting` for that one tick. This package may change the pinned hashes of
scenes that have a `NavSurface` and colliders, which the rules otherwise forbid: list each
old and new hash in the decision and in your proof line, as COMPATIBILITY.md, "Hashes",
asks. The drift hash and every scene without a `NavSurface` must not move.

**Done when.** A planet scene with a wall in its scene file: agents route round the wall
from their first path, in a scenario test that fails on main today; the planet and
planet-crowd modes pass short and long; the navigation budgets hold; the changed hashes are
listed.

## NAV-4 Crowds that pass each other

- Status (NAV-4): done 2026-12-07, PR 271, level usable
- Proof (NAV-4): `cargo test -p engine-nav --test passing`: in the crossing `examples/nav-passing-crowd.scene.json` all 1,000 arrive by 80 s (test limit 100 s; without `NavPassing` 948 in 200 s), same hash on 1 and 4 threads and after a snapshot; `navigation_budgets` passing line 1.35 ms (budget 3.0); mode nav-passing-crowd passes short and long; planet, planet-crowd, planet-wall, nav-room, nav-topdown2d, nav-flat-crowd hash as on main at 3,000 ticks. Cloud Linux, 4 cores.
- Unchecked (NAV-4): Windows hashes (CI); desktop timing; `Intent` agents with `NavPassing` (headway read from the wanted velocity); jams on round worlds.
- Tier: Opus. Size: M. Wave: 2.
- Needs: NAV-1.
- Decisions: 0490, 0491.
- Touches: steering in the navigation crate, `navigation_budgets`.

**Why.** NAV-1 measured it: of 1,000 agents crossing a room with pillars, 95% arrive in 200
seconds and the rest jam where two streams meet. Steering is shared by round and flat
worlds and avoids only the nearest neighbours.

**Build.** Steering that lets opposing streams pass. Choose among what is deterministic and
cheap per agent (keeping to one side, reciprocal avoidance over a capped neighbour list,
yielding by id) by measuring: record the share that arrives and the tick cost of each
candidate in the decision. Opt-in through a new optional component beside the agent's
settings, so existing scenes hash as before. Built: the measurement found no steering rule
better than today's; `NavPassing` changes route following instead (decisions 0490, 0491).

**Done when.** In the crossing test every agent arrives within a stated time; tick cost
stays inside the navigation budget on four cores; the same hash on 1 and 4 threads; the
round-world crowd hashes are unchanged.

## NAV-5 Crowds in the thousands

- Status (NAV-5): open
- Tier: Opus. Size: L. Wave: 2.
- Needs: NAV-4 (passing), CORE-10 (far bands); WLD-11 for bands by distance (without it
  every agent is in band 0); ANI-8 to draw them.
- Decisions: 0492, 0493.
- Touches: the navigation crate (new files), `navigation_budgets`, agent operations.

**Today.** One `NavAgent` is one entity with its own search: 1,000 agents cost 1.0 ms a
tick on a 256 by 256 area (NAV-1). Ten times that, each with a transform, a path and an
animator, is past any budget.

**Build.**
1. Component `Crowd { area, capacity, kinds }`: agents are rows in arrays inside one
   component (position, heading, speed, goal, kind, a few numbers the game owns), not
   entities. `kinds` give speed, size and a model for ANI-8.
2. Shared routes: agents with the same goal follow one flow field per goal, built over
   the area's cells in slices and cached with a bound; a changed cell (NAV-6) repairs the
   fields that cross it.
3. Bands: in band 0 agents steer and avoid as NAV-4 does; further out they move along the
   field without avoidance, then in groups counted per cell. Changing band keeps count
   and place.
4. The game gives meaning: operations and script calls to add, remove, set goals by
   filter, read counts per cell and per goal, and take one agent out as a real entity
   (picked up, spoken to) and put it back. Events: arrived, blocked.

**Cost.** 10,000 agents, 2,000 of them in band 0: 2 ms a tick on four cores. Band 0 grows
with agents; the far bands with occupied cells.

**Done when.** 10,000 agents cross a 1 km map round obstacles to four goals inside the
budget; same hash on 1 and 4 threads and after a save; an agent taken out and put back
keeps its row; a wall added mid-run reroutes within a stated number of ticks; stability
mode; a skill page.

## NAV-6 Navigation that follows the ground as it changes

- Status (NAV-6): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-3 (the ground seam); WLD-9 and WLD-11 for areas over tiles.
- Decisions: 0494.
- Touches: the navigation crate's bake, reads terrain through the core hook only.

**Today.** `NavArea` finds ground height by shape casts and rebakes a region when a
`NavObstacle` moves. Nothing tells it that the ground was dug.

**Build.** A `NavArea` over terrain reads heights through the ground seam, not by casts,
and rebakes the cells inside each changed rectangle, a capped number per tick, oldest
first. Layer numbers the game gives become step costs (NAV-2's costs where they exist).
Over tiles, an area's cells exist for loaded tiles only, and a path that leaves them ends
at the border with a status the game can read.

**Cost.** A dug 64 by 64 patch rebakes in under 1 ms spread over ticks; nothing when the
ground is still.

**Done when.** Agents route round a pit dug in their way and through a ramp raised for
them, in scenario tests; rebake cost inside the line above; hashes equal on 1 and 4
threads; the flat-area tests and hashes are unchanged.
