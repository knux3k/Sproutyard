# 0852: A game's systems push, make and find bodies through engine-sdk

Date: 2026-12-24. Status: accepted. On decisions 0850, 0483 (body seam) and 0311 (game bodies).

## Problem

A game's systems could not push a scene body, ray the world or own bodies without naming
experimental crates.

## Decision

- No feature: `Camera`, `ViewScale`, `view_scale`, `point_of`, `CellPoint`, the cell-aware
  `raycast` with `RayFilter`, `RayHit`, `TileCell`, and the body seam (`BodyAccess`,
  `BodyProbe`, `BodyForces`). Physics now makes `BodyForces` when it starts, so a system takes
  it as `ResMut<BodyForces>`; before, it existed only once some module had written to it.
- With `physics`: the body components, and the game-body calls (`add_body`, `remove_body`,
  `body_state`, `set_body_velocity`, `set_body_pose`, `push_body`, `body_contacts`) with the
  queries `overlap`, `shape_cast`, `raycast_all`, `raycast_first`. The push and velocity calls
  act on game bodies only, so exporting them without `add_body` would give a game nothing to
  call them on. A scene body is pushed through `BodyForces` or `ExternalImpulse`.
- Two rays stay: `raycast` is the seam's (scene colliders, across cells, what scripts cast);
  `raycast_first` also sees game bodies and filters by layer. `engine_physics::raycast` is not
  exported, being the seam's own function without cells.
- `engine_physics::Hit` is exported as `QueryHit`, since `Hit` says too little in a flat list.

## Proof

`crates/engine-sdk/tests/game_bodies.rs`: a system's impulse moves a scene ball, a game body
is added and hit, both on `engine_sdk` names alone.
