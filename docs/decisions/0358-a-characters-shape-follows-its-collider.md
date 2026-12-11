# 0358: A character's shape follows its collider

Date: 2026-12-11. Status: accepted (PHY-17). Focuses 1 (modularity), 3 (performance).

The physics area has no spare number left, so this record takes a spare number of the core
area, lent on the physics page.

## Context

The owner answered the open question under KIT-9: physics rebuilds a character's shape when
its `Collider` changes. Until now a script that changed a character's `Collider` changed the
component and nothing else, because the body is built at load and again only after a live
edit (decision 0350). The characters kit (decision 0686) therefore kept the crouched capsule
as its body and guarded the standing head with its own shape casts, so to rays, triggers and
other bodies a standing character was only crouch height.

## Options

1. Remove the body and build it again from the components (what a live edit does). A new
   body gets new handles, and Rapier would remove and add its contact pairs, which can
   reorder the pairs of other bodies too: the next steps of untouched bodies could change.
2. A standing height as a new optional component beside `CharacterOptions`. More data for a
   game to keep in step with the collider it already has.
3. Change the collider's shape in place when the `Collider` differs from the shape that was
   built. Chosen.

## Decision

- Each physics step, after bodies follow spawns (`sync`) and before the character
  controllers run, `follow_shapes` (`crates/engine-physics/src/backend.rs`) looks at every
  character body: when its entity's `Collider` shape differs from the shape it was built with,
  the new shape is built from the component (scaled by `Transform.scale`, as at load) and set
  with Rapier's `Collider::set_shape`, in place. The collider keeps its handle, so no contact
  pair is removed or reordered; the narrow phase updates the pairs of that collider at the
  step.
- The feet stay: the body moves along the collider's own up (its world rotation times +Y) by
  the change of the lowest point of the shape's local box, with `RigidBody::set_translation`.
  Its `Transform` is written in the same place, so the step does not take the move for a
  script's teleport, and the collider's world pose is set too, so other characters' moves in
  the same tick meet it where it is.
- Growing is refused while it would overlap the world: when the new shape at the new pose
  reaches out of the old shape's box, an intersection query (`PhysicsWorld::intersect_shape`)
  with the character's own filter (not itself, not sensors, its `CollisionLayers`, one-way
  colliders left out) looks for solid colliders. One that the old shape already touches, the
  ground under the feet, counts only where the new shape reaches deeper into it by more than
  0.1 mm (a contact query on each), since the feet do not move. When refused, the body keeps
  its shape, the component's shape is set back to it, and the event
  `character_shape_refused` (`engine_physics::SHAPE_REFUSED`) is logged with the character as
  `entity` and the lowest scene id in the way as `other` (none for a game body). Shrinking
  (the new box inside the old) always works. A shape that cannot be built is set back with a
  `physics_error` event.
- What is "built" is kept in `BodyTracking.shapes`, which is not saved: `add` records each
  character's shape, a removed or rebuilt body drops it. A character missing from the map (a
  restored snapshot, a new group's world) takes its component as built. That is true because
  every step leaves the component equal to the body's shape, taken or set back, so a save
  made while crouched continues exactly (test below).
- No component gained a field (area rule); what a scene sees that is new is the event, and a
  refused `Collider` set back.

### Determinism

Rapier is built with `enhanced-determinism` (decision 0310) and without its parallel or SIMD
features. `set_shape` only swaps the collider's shape and marks it changed; the step then
updates its broad-phase leaf and contact pairs as for any changed collider, with the same
handles. The intersection and contact queries are parry's plain `f32` geometry, run in scene
id order on one thread. Same scene, seed, ticks and input give the same hash; scenes whose
character colliders never change take the same path as before plus one map lookup and one
comparison per character, so their hashes are unchanged (drift hash and every pinned test
but the characters kit's).

## Consequences

- Only characters (`CharacterController`) follow; other bodies change shape through a live
  edit, as before (the package's "Not in this package").
- The comparison is of `ColliderShape` alone: a changed friction or sensor flag on a
  character is still taken only by a live edit, and a changed `Transform.scale` does not
  rebuild the shape.
- A refused shape is asked again by whoever asked: the characters kit asks every tick while
  its crouch key is up, so one event a tick is logged while the head does not fit.
- The broad-phase box of a changed collider is brought up to date at the step: in the tick
  of the change, another character's query that only touches the new part of the shape can
  miss it. Rays and triggers of later ticks see the new shape.
- Cost (release, 4 cloud cores, `engine_budgets` `character_shape_budgets`): a tick in which
  100 characters all change shape takes 0.82 to 0.86 ms against 0.77 to 0.82 ms for the same
  tick with no change; with the check taken out, the unchanged tick measured 0.78 to 0.80 ms,
  so a tick without changes costs nothing measurable. Budget 3 ms. The stability mode
  `kit-characters` runs the path with random crouch input; no new mode, as no scene was
  added.
- Tests: `crates/engine-physics/tests/character_shape.rs` (3D and 2D: crouch and stand with
  the feet kept, a ray at head height hits a standing character and misses a crouched one,
  standing up under a 1.3 m ceiling refused with the event until walked clear, two runs and
  a save made while crouched give the same hash, an unbuildable shape set back).

## Focuses

- Modularity: the kit keeps one collider and no queries of its own; any game gets a
  character that changes size by writing its `Collider`.
- Performance: nothing measurable when no shape changes; about half a microsecond a change.
