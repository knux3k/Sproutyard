# Roadmap: navigation (NAV)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Moved out of [physics-nav.md](physics-nav.md) on 2026-12-09, unchanged
but for NAV-5's record, when that page reached the size limit (package NAV-5). Decision
numbers: NAV 0485 to 0494 (no spare).

## Area rules

- Navigation lives in `crates/engine-nav` (grids, searches, steering, crowds) and its
  operations in `crates/engine-agent/src/nav.rs` and `crowd.rs`. It reads the world through
  core hooks (ray, shape and overlap queries, cell bands), never a module crate.
- Searches, steering and crowds give the same result on every thread count: work on the job
  pool writes only its own result, and results are merged in a fixed order.
- Do not add a field to `NavAgent`, `NavArea` or another existing component: add a new
  optional component whose absence means today's behaviour, so pinned hashes stay.
- Budgets: a new per-tick cost gets a line in `navigation_budgets` or its own test in
  `crates/engine-cli/tests/engine_budgets.rs`, and a stability mode.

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

- Status (NAV-2): done 2026-12-10, PR 342, level usable
- Proof (NAV-2): `cargo test -p engine-nav --test links` (two floors: ladder up and down, walk under, door shut then open, `NavSize` too big for the doorway; mud and road bend routes; same hash on 1 and 4 threads and after a snapshot); `--test nav_links`: five scenario files, hashes pinned (`examples/nav-floors*`, `nav-costs`), script queries capped at `searches_per_tick`; `navigation_budgets`: two-floor bake 12 ms, door scene 0.03 ms a tick; mode nav-floors; older nav hashes unchanged. Cloud Linux, 4 cores.
- Unchecked (NAV-2): Windows hashes (CI); crowd rows on floors or links; links between two areas.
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

Built (decisions 0487, 0488): floors are `NavFloors` beside a `NavArea`; size classes are
`NavSize { clearance }` on agents; a door link blocks its doorway while closed.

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

- Status (NAV-5): done 2026-12-09, PR 290, level usable
- Proof (NAV-5): `cargo test -p engine-nav --test crowd` (all three bands cross round a wall; same hash on 1 and 4 threads and after snapshots, one taken mid-build; a row taken out and put back keeps its row; a wall closed mid-run rebuilds the fields in 8 of the stated 9 ticks and every row arrives); `engine_budgets crowd_budgets`: `examples/nav-crowd-10k.scene.json` all 10,000 arrive by 860 s, 1.73 ms a tick with ~2,000 in band 0 (budget 2.0); mode nav-crowd-10k. Cloud Linux, 4 cores.
- Unchecked (NAV-5): Windows hashes and timing (CI); drawing the rows on screen (ANI-8 hook, no image test); round-world bands; the 5.5 ms peak with 9,100 rows in band 0.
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

Scripts also send one row to a goal (`engine.crowdGoalRow`) and set a row's tag and numbers (`engine.crowdSetData`), added by KIT-20 (0703).

Built (decisions 0492, 0493): a changed cell starts a rebuild, in slices, of every field
on the area (navigation reports that cells changed, not which); rows follow the old field
until the new one is done. Kinds name the entity whose `CrowdDraw` draws them.

**Done when.** 10,000 agents cross a 1 km map round obstacles to four goals inside the
budget; same hash on 1 and 4 threads and after a save; an agent taken out and put back
keeps its row; a wall added mid-run reroutes within a stated number of ticks; stability
mode; a skill page.

## NAV-6 Navigation that follows the ground as it changes

- Status (NAV-6): done 2026-12-12, PR 408, level usable
- Proof (NAV-6): `cargo test -p engine-nav --test ground` (seam heights; agents round a dug pit tick by tick and up a raised ramp; a 64 x 64 cell change read 1,005 cells a tick, oldest first; layer numbers as costs; cells of unloaded ground closed, `NavGroundEdge`; same hash on 1 and 4 threads and after a snapshot with changes waiting); `engine-cli --test nav_ground`: `examples/nav-ground-pit.test.json` and `nav-ground-ramp.test.json` scenario files with real terrain, hashes pinned, never in the trench, 1 = 4 threads; `engine_budgets` `nav_ground_budgets` (release): a 64 x 64 dig 0.56 ms in all, still ground 0.013 ms a tick; modes nav-ground, nav-ground-ramp; older nav tests and hashes unchanged. Cloud Linux, 4 cores.
- Unchecked (NAV-6): Windows hashes and timing (CI); `TerrainTiles` with world cells loading tiles under a moving anchor (the edge is proven with the test ground, not real tiles); round-world ground (NavSurface still probes by rays); colliders on terrain need `NavObstacle`.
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
