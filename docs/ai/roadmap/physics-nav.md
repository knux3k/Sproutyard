# Roadmap: physics (PHY)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers: PHY 0470 to 0484 (no spare; PHY-15 and PHY-16 hold
numbers lent by other areas, decision 0334; PHY-17 holds 0358, lent by core). Navigation (NAV) moved to
[navigation.md](navigation.md) on 2026-12-09, when this page reached the size limit.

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

- Status (PHY-3): done 2026-12-10, PR 325, level usable
- Proof (PHY-3): `cargo test -p engine-physics --test vehicles` (10: settles on its springs, no movement in 10 s braked on 5-15 degree slopes up and across, rolls down unbraked, throttle, brake-then-reverse, steering sides, drawn wheel, 2D ignores it, bad values refused, 20 cars x 3,000 ticks: two runs and a half-way restore give one hash); `--test vehicles` in engine-cli runs `examples/vehicle-race-idle.test.json` (AI rival laps 3 times, wins) and `-drive`, hashes pinned; stability mode `vehicle-race`; budget `vehicle_budgets` (50 cars). Drift hash and proof games unchanged. Cloud Linux, 4 cores.
- Unchecked (PHY-3): Windows hashes of the new scenes (CI after merge); played by hand; drawn wheels in a picture.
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

- Status (PHY-6): done 2026-12-13, PR 430, level usable
- Proof (PHY-6): decision 0478; `cargo test -p engine-physics --test tuning`, `-p engine-agent --test physics_observe --test output_budget`; `engine_budgets physics_budgets` (release, 4 cloud cores): 1,000 cubes 4.2 ms, 5,000 cubes 22.4 ms, 5,000 asleep 5.3 ms.
- Unchecked (PHY-6): 2D and cell-group worlds; sleepers still cost about 1 us a tick each; no hardware numbers.
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: TLS-2 (met: its layers draw colliders, contacts, joints).
- Decisions: 0478.
- Touches: `crates/engine-physics/src/components.rs` (`PhysicsTuning`), `observe.rs`,
  `crates/engine-agent/src/physics_observe.rs`.

**Build.** As built, decision 0478: `PhysicsTuning`, `observe_physics`, budgets.

**Later, not planned now.** Cutting a mesh where it is hit, soft bodies and cloth.
Structures of pieces split beforehand are PHY-16.

## PHY-7 Wind and blasts

- Status (PHY-7): done 2026-12-09, PR 295, level usable
- Proof (PHY-7): decision 0479; `cargo test -p engine-physics --test wind` (speed ratio 4 for 4x mass within 5%, ten blasted boxes equal in two runs), `-p engine-cli --test wind`, stability mode `wind`. Cloud Linux.
- Unchecked (PHY-7): Windows hash of `wind.scene.json` (CI).
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: none. Unlocks: WLD-4 (its grass reads the same `Wind`), PHY-12.
- Decisions: 0479.
- Touches: core `wind.rs`, physics `wind.rs`, agent `blast.rs`, script host.

**Build.** As built, decision 0479: `Wind`, `WindZone`, blasts (`engine.blast`, `physics_blast`).

**Done when.** Met: see Proof.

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

- Status (PHY-9): done 2026-12-09, PR 293, level usable
- Proof (PHY-9): decision 0481; `cargo test -p engine-fluid --test fine` (20,000-tick walk
  exact; wave 384 vs 401 ticks all-fine; shared tiles; still lake asleep; 1 and 4 threads,
  save and load); stability `fluid-fine`; `fluid_fine_budgets` 2.0 ms (budget 3).
- Unchecked (PHY-9): displacement in tiles; headset budget (OWN-1).
- Tier: Opus. Size: L. Wave: 2.
- Needs: PHY-5.
- Decisions: 0481.
- Touches: `engine-fluid` (`fine.rs`, grid halves), `engine-jobs`, agent `fluid.rs`.

**Build.** `FluidFine` and `FluidFocus`, tiles with hysteresis, seams exact (decision 0481).

**Done when.** The ledger stays exact for a focus walking a flood 20,000 ticks; a seam wave
arrives within 10% of all-fine; foci share tiles; one hash on 1 and 4 threads and after
save and load; 0719's reference size meets a recorded budget.

## PHY-10 Fluid over changing terrain

- Status (PHY-10): done 2026-12-10, PR 308, level usable
- Proof (PHY-10): decision 0482; `cargo test -p engine-fluid --test ground` (dug hole: lake
  down 17.58 mm, exact to 0.1 mm; raised ground and an island, volume exact; same under a
  fine tile; houses as `FluidBlock` stand dry and give their place back; a 4 m pond in an
  8 m cell holds 0.5000 m); example `fluid-terrain`; stability `fluid-terrain` p99 1.12 ms
  release (budget 4).
- Unchecked (PHY-10): freezing with unloaded terrain tiles (WLD-9); ponds that are not
  whole eighths of a cell (8-share tables); headset budget (OWN-1).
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

- Status (PHY-12): done 2026-12-10, PR 312, level usable
- Proof (PHY-12): decision 0484; `cargo test -p engine-fluid --test air` (ledger exact with
  sources, sinks and edits; a plume's centre moves 59.89 m in 30 s of a 2 m/s wind; a heavy
  gas 97% in a valley that is a quarter of the area, smoke 25%; same bytes on 1 and 4
  threads and after save, load and continue); example and stability `fluid-gases`; 256 x
  256 with two gases 1.8 ms a step, 0.46 ms a tick every 4 ticks (`--release -- --ignored`).
- Unchecked (PHY-12): gases in fine tiles; headset budget (OWN-1).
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

## PHY-15 Round worlds: fluids, weather and crowds across the faces

- Status (PHY-15): done 2026-12-11, PR 395, level usable
- Proof (PHY-15): decisions 0607/0608; edge table test; tests `round` in engine-fluid and
  engine-weather, `crowd_round` in engine-nav; `fluid_round_budgets` (2% over flat),
  `crowd_round_budgets`; stability `round-planets`.
- Unchecked (PHY-15): round crowds cost 1.3-1.5x flat, not 10%; round fluid bodies, wind
  (drawing WLD-20, fine tiles PHY-18 done); world weather events; terrain-probed crowds; Windows hashes.
- Tier: Opus. Size: L. Wave: 2. Escalate before changing a grid's cell order or a saved
  format.
- Needs: WLD-15; PHY-10, WLD-14 and NAV-5 for their parts (a module that is not in the build
  is skipped).
- Decisions: 0607, 0608.
- Touches: `crates/engine-fluid/src/grid.rs`, `crates/engine-weather/src/step.rs`,
  `crates/engine-nav/src/crowd.rs`, a new hook in `crates/engine-core/src/module.rs`.

**Today.** Fluid, weather and crowd grids were flat; see decisions 0607/0608.

**Build.**
1. One edge table as a hook in core, filled by WLD-15: for a cell on a face edge, the
   neighbour cell on the next face and the quarter turn between them. Each grid module asks
   the table and knows nothing else about the cube; on a flat world the hook is empty.
2. Fluids: one `FluidField` over the six-face strip (WLD-15's layout), joined along the
   edges through the table, so flow, sleep and the exact volume ledger hold across an edge
   and at a corner, where three cells meet (the decision says the carry rule there).
3. Weather: the grid wraps the six faces at its own cell size, wind turns by the table as it
   crosses, and a front passes over an edge without a seam. Weather becomes something a
   world entity can carry, so two worlds in one scene each have their own; the `Weather`
   resource stays the form for a scene with one flat world.
4. Crowds: bands by distance from stream anchors across face edges; flow fields read terrain
   ground on the faces; a row keeps its row across an edge.
5. Reads stay per face (`fluid_read`, `weather_read`, the ground seam), and each takes a
   world where a scene has more than one.

**Cost.** A flat world pays nothing. On a round world a cell on an edge costs one table
lookup more than an inner cell. The budgets for a moving 256 by 256 fluid field and a crowd
of 10,000 rows are measured again on a round world and stay within 10% of the flat ones.

**Done when.** A lake poured across a face edge settles level with its volume exact by the
ledger; a river runs through a corner; a front goes round the world in a pinned number of
ticks with the same hash on 1 and 4 threads; 2,000 crowd rows walk to the far side of the
world; two worlds in one scene keep separate weather through a save; every flat hash is
unchanged; a stability mode.

**Not in this package.** Tides, orbits and seasons (a game drives `TimeOfDay` and the
weather recipe). Air between worlds.

## PHY-16 Structures built in stages that break into pieces

- Status (PHY-16): done 2026-12-11, PR 387, level usable
- Proof (PHY-16): decisions 0626/0627; `engine-physics --test structures` (support, caps,
  hash after save mid-fall), `engine-cli --test structures` (5 stage images), `engine-fluid
  --test structure_pieces` (plank floats); `structure_budgets`; stability `structures`.
- Unchecked (PHY-16): Windows hashes (CI). OWN-1 of 2026-12-11: 112 freed pieces, 1080p p50 1.52 / p99 2.89 ms, headset 2.32 / 3.31 ms, 0 errors.
- Tier: Opus. Size: L. Wave: 2.
- Needs: PHY-4 (`ConvexParts`); PHY-11 for pieces that float.
- Decisions: 0626, 0627.
- Touches: `crates/engine-physics` (new files), `crates/engine-physics/src/shapes.rs`, core
  (a new component), agent operations.

**Today.** A body is whole for ever. A wall cannot go up course by course and a roof cannot
come off in a storm; a game that wants either swaps whole models by hand and loses the
physics in between. Cutting a mesh where it is hit stays "not planned" on this page. This
package is the cheaper thing: pieces that were split beforehand.

**Build.**
1. Component `Structure { pieces, stage }` on one entity: a model whose named parts are the
   pieces, split when the model was made, each with a material name, a mass and the pieces
   it rests on. While it stands it is one fixed compound collider (PHY-4), so a village of
   them adds no awake bodies.
2. Stages: the list of pieces present grows by stage (foundation, frame, walls, roof).
   `structure_set_stage` and a script call add or remove pieces; the collider and the drawn
   parts follow in the same tick.
3. Breaking: `structure_break` takes a point, a radius and a strength, or a list of pieces.
   With the support rule on, a piece whose supports are gone falls too. A freed piece
   becomes a dynamic body with its own convex collider, up to a cap per tick and a cap in
   all; past a cap pieces are removed in a pinned order with an event, never silently.
4. Events for the game: a piece added, a piece freed and why, a structure fallen. What a
   storm or a blow does is the game's: it calls break with numbers.
5. All of it is state: hashed, saved, sent to late joiners. `structure_info` lists stages,
   pieces standing and pieces freed, under 2 KB.

**Cost.** Standing: 1,000 structures of 20 pieces add no tick time while nothing changes.
Breaking: state the time for 100 pieces freed in one tick and the cap that holds a headset
frame.

**Done when.** A house goes up through four stages with a reference image of each; a break
at its base frees the pieces above by the support rule, with the same hash on two runs and
after a save made mid-fall; a freed plank floats (PHY-11); 1,000 standing structures meet
the stated budget; a test reaches the cap and reads the event; a stability mode; a skill
page.

**Not in this package.** Cutting a mesh at run time, soft bodies and cloth (not planned).
What a piece is worth to a game.

## PHY-17 A character's shape follows its collider

- Status (PHY-17): done 2026-12-11, PR 382, level usable
- Proof (PHY-17): `crates/engine-physics/tests/character_shape.rs`, 3D and 2D: crouch and stand with feet kept, a head-height ray hits standing and misses crouched, standing under a 1.3 m ceiling refused with `character_shape_refused`, same hash on two runs and after a save made while crouched; characters kit tests re-pinned; drift hash and other pinned tests unchanged; `engine_budgets` 100 characters changing shape 0.85 ms, 0.80 ms with none (release). Cloud Linux, 4 cores. Decision 0358.
- Unchecked (PHY-17): Windows hashes (CI); nothing played by hand; GPU-only tests (no adapter here).
- Tier: Opus. Size: S. Wave: 2.
- Needs: none. Unlocks: the standing body of the characters kit (KIT-9's open question,
  answered by the owner on 2026-12-11).
- Decisions: 0358.
- Touches: `crates/engine-physics/src/backend.rs` (`sync`, the character step),
  `crates/engine-physics/src/game.rs`; then `kits/characters` and its tests.

**Today.** Physics builds a character's shape at load and again only after a live edit
(`rebuild`, decision 0350). A script that writes a new height to `Collider` changes the
component and nothing else. The characters kit (decision 0686) therefore keeps the crouched
capsule as its body and guards the standing head with its own shape casts, so a ray or a
trigger above crouch height misses a standing character.

**Build.**
1. When the `Collider` of an entity with a `CharacterController` differs from the shape
   that was built, physics changes that body's shape in the same tick, in place. The body is
   not removed (a full rebuild could reorder contact pairs). No new field on an existing
   component (area rule).
2. Growing is refused while the new shape would overlap the world: the old shape stays and
   an event says so, so a character never stands up into a ceiling. Shrinking always works.
   The feet stay where they were.
3. The characters kit then sets its real standing and crouched heights and drops its own
   head casts. Its pinned hashes change: say so in the commit and in PROOFS.md (rule 10).

**Cost.** State the time for 100 characters changing shape in one tick. A tick in which
none changes costs nothing new.

**Done when.** A test crouches and stands a character in 2D and 3D with the same hash on
two runs and after a save made while crouched; a ray at head height hits a standing
character and misses a crouched one; standing up under a low ceiling is refused with the
event; scenes that never change a collider keep their hashes (drift hash and proof games
unchanged); the kit's course passes with its new hashes.

**Not in this package.** Shapes of bodies that are not characters (a live edit changes
those today).
