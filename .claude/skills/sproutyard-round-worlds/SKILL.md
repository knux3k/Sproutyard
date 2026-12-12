---
name: sproutyard-round-worlds
description: Round worlds (point gravity, characters whose up follows position, walk, jump, jetpack, swim) and crowd pathfinding on planets, flat 3D levels and 2D maps. Use when a game has round worlds or agents needing paths.
---

# Round worlds, and navigation anywhere

All opt-in components; set the scene's `PhysicsSettings` gravity to zero when wells are used.

## Gravity and characters

1. On each planet or moon entity (its `Transform` translation is the centre): a
   `GravityWell` (`surface_gravity`, `radius`, `range`; 0 range pulls everywhere). Wells add
   up, so crossing from one body to another just works. Dynamic bodies fall toward them.
2. Optional `SphereFluid` on the same entity: an ocean (`radius`, `buoyancy`, `drag`).
   Optional `GravityZone` (`radius`, `gravity`): uniform gravity inside a sphere, for a flat
   area round a landing site where things stand straight up; wells are ignored inside it.
3. A walking character: `CharacterController` plus `PlanetCharacter` (`align_speed` in rad/s,
   `thrust` for a jetpack with `thrust_action`, `climb_speed` above 0 for a hover pack that
   eases to a steady climb with gravity off, `face_movement` for AI). It walks in its own
   tangent plane, jumps along up, swims inside a fluid. Turn the player by yawing its
   `Transform` rotation about its up; read `PlanetState` (`up`, `gravity`, `swimming`) for the
   camera.
3a. Ground made in code (a game mesh, `mesh:<name>`): give the planet entity a `Collider`
   with `TriMesh { model: "mesh:<name>" }`. The body appears once the mesh is stored and
   follows it when the mesh is stored again after an edit.
4. Scripts or AI steer it with `MoveIntent` (world velocity, `jump`) instead of actions.
5. VR: put `XrCharacter` on the rig with this body (skill `sproutyard-make-vr`).
5a. Terrain to dig and world cells on the planet (`RoundWorld`, six faces): `ground.md`.
6. Moves placed by game code (a climb, a grapple swing, a vault): insert `CharacterPlaced` and
   set the `Transform` each tick; remove it to hand the body back (works on flat worlds too).

## Navigation (round, flat 3D, 2D)

1. The walkable place, on one entity:
   - planet: `NavSurface` (`resolution` cells per cube edge, about radius × 1.6 /
     resolution m; `max_grade`, 1 = 45°; `probe` m round `radius` for the ground ray, 0 =
     smooth; `sea_level`, `clearance`);
   - flat level or 2D map (Unity's NavMesh): `NavArea` (`size`, `cell` m, `max_grade`,
     `step_height`, `clearance`) on an entity whose `Transform` centres it. 3D: XZ plane,
     ground from colliders; 2D physics: XY plane, colliders block.
2. `NavObstacle` (`surface`, `radius`): walk round it; moving it re-plans only those crossing.
3. `NavAgent` (`surface`, `goal`, `speed`, `acceleration`, `radius`, `height`,
   `arrive_distance`, `drive`): Direct moves it on the ground (crowds; 2D keeps z), Intent
   writes `MoveIntent` for a character. New `goal` re-plans; `active` false stops it.
4. `NavAgentState.status`: Waiting, Moving, Partial, Arrived, Unreachable.
5. `NavSettings` (searches per tick, neighbour distance): tune only when measured.
6. Crowds that meet head-on in gaps or round pillars: add `NavPassing` (`corner_sight` 4,
   `jam_cost` 4) beside each `NavAgent`; they take corners by sight and plan round jams.
7. Thousands (a city, an army): one `Crowd` whose agents are rows, not entities; see
   `crowds.md`.
8. Ladders, jumps, doors, mud and roads, storeys and bridges, big agents, routes asked
   from scripts: `links.md`.
9. A flat `NavArea` over `Terrain` or `TerrainTiles` that is dug or streamed: add
   `NavGround` (`cells_per_tick` 2048, `cost_number` -1, or the index of the layer number
   that is its step cost in percent, 0 = not walkable). Ground comes from the terrain, not
   colliders (rocks and houses on it need `NavObstacle`); digs are re-read a few ticks later;
   cells of unloaded tiles are closed and an agent aiming past them stops at the edge with
   `NavGroundEdge`.

Surfaces with physics bake after the first physics step: agents report Waiting for one tick.
A round wall must be taller than `probe` to block (a lower one is ground); its cells get a
`clearance` ring. Rust: `engine_nav::bake_with` for a height function; `rebake` after
terrain or colliders change (a flat area re-probes only the tiles touched).

## Check it

- `nav_agents` with `ticks` set: counts per status; everyone should reach Arrived.
- `nav_path` between two points: corners and `complete`.
- `perf_sim` on the scene before and after adding agents.
- Add the scene to the stability suite (`sproutyard-test-game`).
