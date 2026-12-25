# Roadmap: places built on water (waves, surge, floats, ropes, crowds that ride)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-24 (decision 0920) for games whose people live on moving
water: floats roped together, walked over by crowds, lifted by storms and hit by great waves.
The packages belong to the physics (PHY), navigation (NAV), animation (ANI) and world (WLD)
areas and keep their rules; this page holds them because `physics-nav.md` and `navigation.md`
are full. Decision numbers 0921 to 0929 are set aside for them and named on each one's
`Decision numbers` line. Planned only: no package starts before a game asks for it.

## Area rules

- The rules of [physics-nav.md](physics-nav.md), [navigation.md](navigation.md),
  [crowd-lives.md](crowd-lives.md) and [water-cycle.md](water-cycle.md) hold: opt-in
  components beside the old ones, exact water, integer or `+ - * / sqrt` steps, the same
  bytes on 1 and 4 threads and after a save and load, a budget test and a stability mode.
- **Mechanism, not meaning.** The engine moves water, floats, ropes and rows. What a float
  is, what a rope is made of, when a storm comes and what a broken town does are the game's.
- **Coarse water is the case that counts.** Every package proves itself on 4 m and 8 m cells
  stepped every 4 ticks in bands (`FluidBands`, 0863), flat and round, not only on fine tiles.
- **Round worlds first.** The first use is a round world of about 1.3 km radius with one sea of
  about 2 km for great waves, not waves over the whole world. The figures below come from flat
  fields, so each fluid package measures its flat trial again on a round world, across a face
  edge and a corner, before it builds on it.
- **State cost beside the sea's own.** A moving sea is the largest cost here. Each package
  states its own cost on 4 cloud cores in a release build, and the sea's with it.

**Today** (main at d5c8868, with the open water pull requests), measured on 4 shared cloud
cores; the test is described in decision 0920.

| Need | What there is | Limit found |
| --- | --- | --- |
| Wind on water | PHY-14 pushes the surface; the shore rises as the textbook says | real wind is weak: a 30 m/s storm over 1 km lifts 4 m deep water 2 cm |
| Long waves | the coarse step, exact volume | a wave 200 m from crest to foot keeps 86 % of its height after 300 m and under a fifth after 900 m (PHY-21 says why) |
| Waking a sea | a 200 by 2,048 m rise on a resting 2 km sea of 8 m cells | no hitch in bands (1.2 to 1.5 ms ticks), but the sea then stays awake: 1.5 ms mean, 2.6 ms p99, still moving after 30 minutes |
| Floating bodies | PHY-11: buoyancy, drag and drift work in cells of any size on flat fields | none on round worlds; no level pushed aside in cells over 1 m; a tall load on a float sinks it too deep (PHY-23) |
| Ropes | `Joint` of kind `Rope`: slack, between two bodies or to a world point | one joint an entity; no strain to read, no breaking; drawn straight |
| Riding | characters ride dynamic bodies (0470); child colliders join their parent's body (0475) | `Structure` stands on a fixed body only |
| Crowds that ride | rows are kept in their area's own space and the area follows its entity | a row cannot leave its area; no link between two areas |
| Water for walkers | `FluidSwim` on entities over flat fields | crowds and paths know nothing of depth or flow; no swimming gait |

## Order

PHY-21, then PHY-22. PHY-23, its round-world step first (it may land alone), then PHY-24 and
PHY-25 (either first). NAV-11 after PHY-23, its
rope part after PHY-24. NAV-12 after NAV-11 (same crate) and ANI-19 after ANI-16. WLD-29 last.
One thread at a time in `crates/engine-fluid`, `crates/engine-nav` and the crowd renderer: the
water-cycle, crowd and body packages come first in those lanes.

## PHY-21 Waves that keep their height

- Status (PHY-21): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-13, the banded step (0863) and the deep-water limit (0874) on main.
- Decision numbers: 0921.
- Touches: `crates/engine-fluid/src/grid.rs` (`outflow`, `settle`), `fine.rs` (the seam),
  `lib.rs` (a component and the edit), `crates/engine-agent/src/fluid.rs`, the skill page.

**Why.** A long wave dies within a kilometre. The cause is in the step, not the cell size: a
face has two one-way pipes. When the pull turns against a flow, the flowing pipe slows by the
pull and the opposite pipe starts from zero by the same pull, and `settle` then takes the
second off the first, so water slows down twice as hard as it speeds up. A trial of one signed
flow a face (the opposite pipe first uses up what flows against it) kept at least 82 % of the
height over 1.5 km, at 4 and 8 m cells, in bands, for waves 0.15 to 4 m high on 10 m of water
(0920). The step cost about 10 % more in one run.

**Build.**
1. Opt-in component `FluidLongWaves` beside a `FluidField`: one signed flow a face, on the
   coarse grid and in fine tiles alike, the seam between them and band edges included. The old
   step stays the default: the trial changed six fluid tests (water sloshes longer), so hashes
   would move.
2. The type's own `viscosity` still damps (the built-in water loses 5 % of its flow a second,
   which alone halves a wave in under half a minute): the skill page says what to set.
3. `fluid_displace`: moves a stated volume from one rectangle or disc to another in one tick,
   exact, refused whole when the source has too little. With `ramp` ticks it is spread out.
   A sudden rise of the ground already lifts the water on it (PHY-10).
4. Coming to rest: long waves ring in a closed sea for a long time and each awake cell costs.
   Waves under a height the component names fade faster, volume exact, so the sea sleeps.

**Cost.** No more than 15 % on the fluid step. A sea that a great wave has woken costs what a
moving sea costs: 65,000 cells of 8 m about 1.6 ms mean and 2.6 ms p99 a tick in bands. It
grows with the awake cells: 390,000 cells (a whole round world of 1.3 km radius) would be
about six times that and does not fit a headset frame. A game keeps great waves to a sea it can
afford, by its size, by larger cells or by land between seas.

**Done when.** On 4 and 8 m cells with `FluidLongWaves`, a wave 200 m long or longer keeps at
least 80 % of its height and its speed within 20 % of sqrt(g h) over 1.5 km, in bands, flat
and over a 2 km sea on a round world of 1.3 km radius that spans a face edge and a corner; it
steepens and runs up a shelving shore and floods land
beyond, every cm3 counted; the 30 m deep case does not grow (the trial's leading crest rose from
1.5 to 2.1 m in 150 s: find out why first); waking a resting 2 km sea adds no tick over twice
the moving mean, with even deposits (`calm`, WLD-23) on; the sea sleeps again within a stated
time; a field without the component keeps every pinned hash; budget lines; a stability mode.

## PHY-22 Storm surge

- Status (PHY-22): open
- Tier: Opus. Size: S. Wave: 2.
- Needs: PHY-14, PHY-21, WLD-23 (for `calm`).
- Decision numbers: 0922.
- Touches: `crates/engine-fluid/src/grid.rs` (the lean in `outflow`, `water_push`), `lib.rs`,
  `calm.rs` tests, `crates/engine-agent/src/fluid.rs`.

**Why.** Wind already piles water on the shore it blows to, by the right physics, which is
centimetres at the scale of a game's sea. A game wants metres, from the same local wind.

**Build.**
1. Component `FluidSurge { rise_per_km, at_mps, calm_mps }` beside a `FluidField`: the
   surface leans by `rise_per_km` where the wind blows at `at_mps`, with the square of the speed
   and whatever the depth, and not at all under `calm_mps`. It adds to PHY-14's push and reads
   the same wind per block, so a storm that covers part of the sea leans that part only. A lean
   given directly is needed: strengthening the wind instead meets the push's cap (2^36).
2. `calm` needs no switch. Its bodies are cells that send nothing, so water the storm moves
   leaves them by itself and takes rain cell by cell, and joins again when it rests. This
   package proves it and measures the search while a storm crosses.
3. `fluid_read` reports the lean at a point, so a game can warn of a surge.

**Cost.** The moving part of the sea, as for any wind (about 1 ms mean and 1.5 ms p99 for a
1 km sea of 8 m cells in bands), plus finding the calm bodies again as the storm's edge moves:
stated, target under 0.3 ms a tick mean and no tick over 1 ms of it.

**Done when.** A storm crossing a 2 km sea, flat and on a round world over a face edge, raises
the lee shore by `rise_per_km` within 15 %,
drops the windward one, floods low land and drains back, with the joint water total equal
every pass and `calm` on; the still part of the sea stays asleep; the time to pile up is
stated for 4, 10 and 30 m of water (the trial reached nine tenths in two minutes over 1 km of water 10 m deep);
hashes on 1 and 4 threads and after a load mid-storm; budget lines.

## PHY-23 Floats that carry, tilt and sink

- Status (PHY-23): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-11, PHY-15, PHY-18.
- Decision numbers: 0923.
- Touches: `crates/engine-fluid/src/bodies.rs`, `crates/engine-core/src/bodies.rs`,
  `crates/engine-physics/src/dims.rs` (`probe`), a new component file in
  `crates/engine-physics/src/`, agent operations, `engine_budgets`.

**Why.** Any dynamic body floats in any flat field already, also on 8 m cells (a 10 m raft
rides a wave there to the centimetre). Three things stop a town of them. The probe spreads a
body's whole volume evenly over the box round all its colliders, so a house on a raft counts as
hull: a 10 m raft with a light house floats 0.45 m too deep. Bodies ignore the fields of round
worlds. And nothing says how loaded a float is, or lets it fill and go down.

**Build.**
1. Round worlds, first and on its own if that helps: the body pass takes the face, cell and up
   at the body (as `FluidSwim` must too), so floats, crates and swimmers work on a planet's sea.
   Switched on by a marker beside the round field, so scenes without it keep their hashes.
2. Component `FloatHull { boxes, load_kg, load_at, flooded }` on a body: up to four boxes in
   the body's space that hold out water, probed instead of its colliders; an extra load and
   where it sits (a crowd's weight, stores), as a force; and how much of the hull is full of
   water. With `leak` a hull whose deck is under water fills at a rate and sinks.
3. State `FloatState { draught, freeboard, tilt, afloat }`, written each tick, and events
   when a float goes under or runs aground.
4. The surface under a point is blended between the cells round it (behind the component), so
   a float smaller than a cell tilts with the wave and does not step as it crosses a cell edge.
5. Pushing water aside stays off in cells over 1 m: a float is too small a part of one. The
   record says how much level that leaves out.

**Cost.** Measured without the package: 300 rafts on a moving 512 m sea, 0.62 ms mean and
1.24 ms p99 for the whole tick, the sea included. Target with hulls: under 0.4 ms mean for 300.

**Done when.** A crate and a raft float at their weight's draught, drift and cross a face edge
and a corner on a round world's sea as on a flat one; a raft with a tall light house
floats at its weight's draught within 2 cm;
loads move its trim as worked out by hand; one overloaded or flooded sinks and says so; 300
floats ride a storm and a great wave on 4 and 8 m cells, flat and round, with one hash on
1 and 4 threads, two builds (Linux and Windows) and after a save mid-wave; bodies without the
component keep their hashes on flat fields; budget lines; a stability mode; the skill page.

## PHY-24 Ropes that hold, slacken and break

- Status (PHY-24): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: the joints of decision 0310; PHY-23 for the proof scene only.
- Decision numbers: 0924.
- Touches: a new file in `crates/engine-physics/src/`, `dims.rs` and `backend.rs` (joints),
  `crates/engine-line` (drawing), agent operations, the script host.

**Why.** The physics has a rope joint with true slack. It sits on one of the two bodies, one to
an entity, reports nothing, never breaks and is drawn as a straight line.

**Build.**
1. Component `Rope { a, a_at, b, b_at, length, stretch, strength }` on an entity of its own,
   so a body may have any number: slack under `length`, pulling as it stretches up to
   `length * (1 + stretch)`; `b` empty ties to a world point (a mooring to the sea floor).
2. State `RopeState { strain, slack_m, broken }`: strain is the pull over `strength`, from
   the solver's own impulse, smoothed over a stated few ticks so that a jerk of one step does
   not break it. Over 1 it breaks: an event with the rope and its ends, and the pull is gone
   next tick. A game may also cut, mend or change the length (a winch).
3. Drawing: a sagging curve worked out from the slack, tightening to a line as it is
   strained, through the ribbon hook; `strain_color` optional. The points along the rope are
   drawn only: it does not touch bodies or water on its way.
4. `rope_list` (bounded, most strained first) and script reads.

**Cost.** Measured: 285 rope joints between 300 rafts add 0.25 ms to the mean tick. Target:
500 ropes under 0.5 ms with strain read, and 500 drawn within 0.2 ms of render CPU.

**Done when.** A hanging weight reads its own weight as strain within 2 %; slack ropes read 0;
a chain of rafts in a rising sea breaks at the weakest rope, the same one on every run, thread
count and system; 500 ropes meet the cost; a save mid-strain goes on the same; a stability mode;
a reference image of a slack, a taut and a broken rope.

**Not in this package.** Ropes that wrap round things, knots, cloth, nets.

## PHY-25 Structures that ride

- Status (PHY-25): open
- Tier: Opus. Size: S. Wave: 2.
- Needs: PHY-16, PHY-23.
- Decision numbers: 0925.
- Touches: `crates/engine-physics/src/structure.rs`, `shapes.rs`, `backend.rs`.

**Why.** Plain child colliders already ride a dynamic body and add their mass. A `Structure`
(built in stages, broken in pieces) stands on a fixed body of its own, so it cannot.

**Build.** A `Structure` whose entity is `ChildOf` a body becomes part of that body: standing
pieces join its compound shape with their masses, a change of stage changes mass and trim in
the same tick, a freed piece leaves with the body's velocity at that point. Drawn pieces follow
the body between ticks as other children do. The support rule reads the platform's up, not the
world's. A stage change rebuilds only that body's shape.

**Cost.** Stated for 300 platforms of 40 standing pieces: nothing in the tick while nothing
changes beyond the bodies' own cost, and the time of one stage change.

**Done when.** A house raised in four stages on a float trims it as each lands; walls blown off
in a swell fall into the water and float; a rider on the deck is not shaken off by a change of
stage; the same hash on 1 and 4 threads and after a save mid-fall; fixed structures keep their
hashes; budget lines.

## NAV-11 Crowds and paths over platforms that move

- Status (NAV-11): open
- Tier: Opus. Size: L. Wave: 2. Split the character paths (step 5) off if it grows.
- Needs: NAV-2, NAV-8, PHY-23; PHY-24 for the rope part.
- Decision numbers: 0926.
- Touches: `crates/engine-nav/src/` (new files beside `crowd.rs` and `crowd_route.rs`,
  `lib.rs` surfaces and links), `CrowdAccess`, agent operations, the script host.

**Why.** An area follows its entity, and a crowd's rows are kept in the area's space, so a crowd
on one platform rides it today. But a crowd has one area, a link joins two points of one area,
and a town of a hundred platforms needs people who walk from one to the next, over gangways that
stretch and part.

**Build.**
1. `NavGroup` on an entity lists areas (platforms, and the shore's) that a crowd may use
   together. A row then holds its area too; its place stays in that area's space, so moving a
   platform costs its rows nothing. A row's state text is unchanged for crowds without a group.
2. `NavBridge { a, a_at, b, b_at, max_length, max_step, cost }` joins points of two areas:
   open while the gap and the height difference are within its limits, or while the `Rope`
   it names holds. It closes with a stated margin, so a swell does not flicker it.
3. Routes in two levels: platforms and bridges as a small graph, then NAV-8's tile graph inside
   each platform, whose cells never change because the platform moves. A bridge that opens or
   closes changes one edge: only rows whose route used it ask again, through NAV-8's queue.
4. A row on a bridge is placed between its two ends as they are now, and steps off or falls (an
   event; the game or NAV-12 decides) when it closes under it. Rows cut off read `blocked`
   and are listed by the group of platforms they are on.
5. `nav_path` and `NavAgent` across a group; a character walks it with `ride_platforms`.
6. Rows stand along the platform's own up in the drawing.
7. The weight of the rows on each platform, summed where they stand, for `FloatHull.load_kg`
   when the game switches it on.

**Cost.** 2,000 rows on 200 platforms with 400 bridges: under 2 ms mean and 4 ms worst (NAV-8's
own budget), a closed bridge under 0.2 ms in the tick it closes, both stated.

**Done when.** 2,000 rows with places of their own walk between 200 platforms on a moving sea;
bridges part and rows go round or are named as cut off; one hash on 1 and 4 threads and after a
save with rows on bridges; flat and round worlds; a crowd without a group keeps its hashes and
cost; a stability mode; budget lines.

**Not in this package.** Rows that push each other off, or lose their footing as the deck tilts:
the tilt is there for the game to read.

## NAV-12 Swimmers and boats

- Status (NAV-12): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: NAV-8, NAV-10 (its per-row state), NAV-11 (climbing out), PHY-23 (round seas).
- Decision numbers: 0927.
- Touches: `crates/engine-nav/src/` (a new file, `ground.rs`), `FluidAccess` in
  `crates/engine-core/src/module.rs` (a bulk read), `CrowdAccess`, agent operations.

**Why.** Crowds and paths close cells below a sea level and know nothing else of water. The
state NAV-10 adds for rows in the air is the pattern for rows in the water.

**Build.**
1. A bulk read in the fluid seam: depth, surface and flow at a list of points in one call.
2. `NavWater` beside an area or surface: per kind, the depth it wades to (slower with depth),
   the depth it swims from and its speed there, and the draught a boat needs. Cells change
   between wade, swim and dry a capped number a tick, with a margin, as NAV-6 follows ground;
   flow makes a cell dearer against it, in steps, not each ripple.
3. A swimming row keeps to the surface, is carried by the flow it reads, and goes to the
   nearest place it can climb out (a shore, a platform's edge) when the game says so.
   `crowd_read` gives depth, flow and seconds in the water; drowning, cold and rescue are the
   game's.
4. Boats: a boat is a body with a `FloatHull`. `BoatDrive { thrust, turn, target }` pushes and
   steers it along a `nav_path` over water deep enough, against wind and flow, and holds or
   docks at a point. Rows may ride it as a platform of a `NavGroup`.

**Cost.** 500 swimmers under 0.3 ms and 50 boats under 0.2 ms a tick, stated apart from the sea;
flooding cells within NAV-6's caps.

**Done when.** A crowd caught by rising water wades, swims, drifts with the flow and climbs out;
paths avoid deep or fast water at a cost and use a ford when it falls; a boat goes round an
island against a current and docks at a moving platform; one hash on 1 and 4 threads and after a
save; crowds without the component keep theirs; budget lines; a stability mode.

## ANI-19 Swimming for any body

- Status (ANI-19): open
- Tier: Opus. Size: S. Wave: 2.
- Needs: ANI-15, ANI-16; NAV-12 for crowds in water.
- Decision numbers: 0928.
- Touches: `crates/engine-anim/src/gait.rs` and a new file beside it, the band bake of ANI-16,
  the crowd draw hook.

**Why.** ANI-15 makes walking for any stance and limb length, and needs ground under the feet.

**Build.** A swimming gait from the same legs and spine: body laid toward level by speed,
limbs in a paddle (alternate, by pair) or a kick, a spine wave for bodies with short limbs or a
tail, treading upright when still. Entered and left by depth over hip height with a margin, blended
by `AnimGait`'s weight. For crowds it is one more gait in ANI-16's bands (its bytes stated).

**Cost.** As ANI-15 for full bodies; nothing more per crowd copy than another band.

**Done when.** The made body of ANI-15 wades, swims, treads and walks out at five stances with
no limb through the body and no jump over a stated size at either change; 500 crowd copies swim
within ANI-16's cost; a stability mode; a reference image.

## WLD-29 Far views of things that move

- Status (WLD-29): open
- Tier: Opus. Size: S. Wave: 2.
- Needs: WLD-13, WLD-21, PHY-23; PHY-25 for structures.
- Decision numbers: 0929.
- Touches: `crates/engine-cells/src/far.rs`, `far_draw.rs`, a new component in
  `crates/engine-core/src/`, the bulk draw hook.

**Why.** Far stand-ins are baked in place for each cell of the world, so a float that drifts
would be drawn where it was baked, or not at all once its cell is far.

**Build.** `FarBody` on a body with children: one merged stand-in of everything on it (the
baker's boxes and vertex colours, 0448), kept by its content so that equal floats share one, built
off the frame when the load changes, drawn past a distance at the body's present place and turn
in one bulk draw a shape, with the fade of `FarViews`. The bake leaves such bodies out of their
cell. Far ropes and bridges are plain lines, dropped below a pixel's width.
A float the game places itself belongs to no cell, so it goes on being simulated wherever the
player is, at PHY-23's cost; one that a cell brought leaves with its cell, stand-in and all.

**Cost.** 300 floats of 40 pieces far away: under 0.2 ms of render CPU, and one draw for each
different float; memory a stand-in stated.

**Done when.** 300 floats with buildings are followed from near to far while they move with no
jump over a stated size at the change; a new building shows on the stand-in within a stated
time; hashes do not change; reference images near, at the change and far.
