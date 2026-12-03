# 0472: One-way platforms

Date: 2026-12-02. Status: accepted. Package PHY-2. Focuses 1 (modularity), 3 (performance).

## Context

Platformers need ledges a character jumps up through and lands on, and drops down through
on request (Unity's `PlatformEffector2D`). Tile maps (TWO-1) already had a `one_way` flag on
palette entries, but such cells got no collider. Dynamic bodies and characters are moved by
different code: Rapier's solver for bodies, the kinematic character controller's shape casts
for characters.

## Options

1. One mechanism for both: switch off collision with the platform per pair through Rapier's
   pair filter. A pair filter only says yes or no for a whole pair and has no memory, so a
   body half way through would snap back on top the moment the filter said yes.
2. Bodies through Rapier's contact hook (`update_as_oneway_platform`: a contact counts only
   when its normal faces the front, and a pass that started goes on until the two separate);
   characters through the query filter of the controller's casts (a one-way collider exists
   for a character only while the whole character is in front of its front face).
3. Our own sweep for both. A second solver, against decision 0310.

## Decision

Option 2, opt-in through two new components.

- `OneWay { direction }` beside a `Collider`: the front direction in the entity's own
  space, so it turns with the entity. Read when the body is built, like `CollisionLayers`.
- The direction is stored in the collider's Rapier user data (bit 65 marks a one-way
  collider, bits 72 to 95 hold the unit direction as three signed bytes). It is then saved
  with the collider in snapshots, needs no table that a snapshot would have to carry (the
  physics snapshot format is unchanged), and the contact hook and the query filter read it
  from the collider they are given. Scene ids and game keys keep bits 0 to 64. 1/127
  quantization moves a tilted front by under half a degree; up, down and the axes are exact.
- Bodies: one-way colliders set `ActiveHooks::MODIFY_SOLVER_CONTACTS`; the step passes a
  hook that calls Rapier's `update_as_oneway_platform` with a 60 degree arc. Rapier calls a
  hook only for pairs where a collider asks for it, so other pairs run exactly as before.
  The pass-through state lives in the contact manifold's user data, saved with the narrow
  phase.
- Characters: the controller's queries (ground probe, `move_shape`, push impulses) get a
  predicate. A one-way collider counts when the character's lowest point along the front
  direction is no more than 5 mm behind the collider's furthest point along it (support
  points of convex shapes; the bounding box for meshes). Rising through, a character is not
  wholly in front, so it passes; falling onto the ledge from above, it is, so it lands.
- Drop through: `OneWayDrop { action, drop, dropping }`. `drop` (scripts) or a press of
  `action` starts a drop when the character stands on a one-way collider within 10 cm under
  it, and is reset either way, like `CharacterInput.jump`. While `dropping` the character
  meets no one-way collider; it ends when nothing one-way is within 10 cm under the
  character or it stands on something else. Two one-way ledges less than 10 cm apart are
  dropped through together.
- Game bodies: `set_body_one_way(world, key, direction)`. Tile maps merge one-way cells
  apart from solid ones and make them one-way with the map's local +Y.

Deterministic: plain Rapier API under `enhanced-determinism`; the predicate and the hook are
pure functions of the colliders' poses and user data, called in Rapier's fixed order.

## Consequences

- Scenes without `OneWay` hash as before (drift hash and proof games unchanged; a predicate
  that accepts every collider changes no query result).
- Queries and script rays still hit one-way colliders.
- `OneWay` added or removed at run time takes effect when the body is built again (as
  `CollisionLayers`).
- Focuses: per character step, one bit test per candidate collider, two support-point
  queries per one-way candidate, and one short shape cast while a drop is asked or running.
