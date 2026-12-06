# 0475: Compound bodies, collider offsets and height fields

Date: 2026-12-06. Status: accepted. Package PHY-4. Focuses 1 (modularity), 2 (context), 3
(performance).

## Context

Physics built one body with one collider per entity, centred on it. A child entity with a
`Collider` (decision 0272) became its own kinematic body that followed its parent, so a
table made of a top and four legs under a dynamic body pushed against itself instead of
being one rigid thing. Unity games put colliders on child objects and move a collider's
centre all the time; terrain needs a height field, not a triangle mesh of every cell.

## Decision

Three opt-in additions; a scene without them builds the same Rapier world in the same order,
so every pinned hash stays (checked: drift hash, the physics test files, the PHY-1 and PHY-2
scenes).

- **Compound bodies.** A `Collider` on an entity without its own `RigidBody`, whose `ChildOf`
  chain reaches an entity with a `RigidBody` (not a character), is a part of that body: a
  second Rapier collider on the same body (`insert_collider` with a parent), at the pose the
  composed `ChildOf` links give relative to the body (`hierarchy::compose`, so it matches
  where the hierarchy draws the part, including the body's scale), with its own density,
  friction, layers and one-way setting. Rapier then sums the parts' mass and inertia and
  never collides the parts of one body with each other. The part keeps its own scene id in
  the collider's user data, so rays, overlaps and collision events name the leg that was
  hit. A `RigidBody` without a `Collider` of its own is allowed when at least one part joins
  it (it was refused before: an addition). Physics writes nothing back to a part's entity;
  its `ChildOf` places it. In the handle table a part is kind 4 with the body's handle, so
  the snapshot format is unchanged.
- **Build order.** Parts are built after every body (load, `sync`, live edit). Colliders
  that are not parts keep their id order: the order Rapier sees decides contact order, so
  old scenes are untouched.
- **Run-time changes.** Each tick, before new bodies are built, physics compares every
  child collider and every part with what its `ChildOf` chain says now (which body, which
  pose). A changed one loses what was built for it and is built again in the same tick:
  moved on its body, joined to another body, or, with no body above it, the kinematic
  follower a child collider always was. Parts whose body was removed (despawned, switched
  off, rebuilt by a live edit) are forgotten and join again. Only entities with `ChildOf`
  are looked at, so scenes without children pay one component lookup per entity, as `sync`
  already did. A collider that gains a body above it at run time becomes a part; one that
  never had one is left exactly as before.
- **`ColliderOffset { translation, rotation }`.** A new component (not a field on `Collider`,
  which would change every scene's hash): the collider's pose on its body, translation
  scaled by the entity's scale like the shape's sizes. A dynamic body's centre of mass moves
  with it. A character controller casts its shape from the collider's pose and moves the
  body by the same amount, so a capsule can sit with the entity's origin at its feet. On a
  part it applies after the `ChildOf` placement. Without it the builder is not touched, so
  no float changes.
- **`HeightField { heights, size }`.** Rapier's height field with `FIX_INTERNAL_EDGES`,
  centred on the entity, `size.x` by `size.z` metres, heights times `size.y`. Heights come
  from an image's first channel (new `marionette_assets::load_heights`, which keeps 16-bit
  PNG samples; integer samples map to floats the same way on every machine) or from a game
  mesh laid out as `GameMesh::grid` lays it out, rebuilt when the mesh is stored again like
  `TriMesh`. Image rows run along +Z and columns along +X. 2D uses the first row. Grids
  smaller than 2 by 2 and non-finite heights are refused with `physics.shape` before Rapier
  sees them (it stops the process on them), and a height field on a dynamic body is refused
  (no volume, no mass).
- **Queries.** `marionette_physics::overlap` and `shape_cast` take `ConvexParts` and
  `HeightField` shapes, loaded from the scene folder. The operations `observe_overlap` and
  `observe_shape_cast` take `ConvexParts` only: the core tool listing is pinned (decision
  0657) and a height field as a query shape is rare, so its schema was not worth its bytes on
  every request.

Determinism: all of it is Rapier with `enhanced-determinism` (compound colliders and height
fields are ordinary Rapier shapes); the part placement uses only `+ - *` through
`hierarchy::compose`.

## Rejected

- One body per part joined by fixed joints: joints stretch under load, cost a solver row
  each, and the table would not have one mass.
- A `parts` list inside `Collider`: changes the type of every scene's collider, and a part
  could not carry its own layers, one-way setting or scene id.
- Watching `ChildOf` changes through change detection: the physics step is one exclusive
  system with no stored system state, and a per-tick comparison of the few child colliders
  is cheaper than keeping that state in step with snapshots.

## Not done yet

- Joints and forces on a part's entity act on its body as a whole (anchors in the body's
  space); not documented further until a game needs it.
- A part's scale is read when it is built; scaling a body at run time does not resize parts
  (as for every collider today).
- A character as the body of parts: its controller casts one shape, so parts under a
  character stay separate kinematic colliders, as before.
