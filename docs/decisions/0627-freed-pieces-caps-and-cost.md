# 0627: Freed pieces are scene entities, capped per tick and in total; standing ones cost nothing

Date: 2026-12-11. Status: accepted. Package PHY-16.

## Context

PHY-16 asked that freed pieces become dynamic bodies, that their number is capped with
events, that 1,000 standing structures add no tick time, and that freeing 100 pieces fits a
headset frame.

## Decision

- **A freed piece is a plain scene entity**: `Transform`, `RigidBody` (dynamic), `Collider`
  `ConvexHull` of the stored game mesh, `Model` of the piece, `Velocity`, and
  `StructurePiece {structure, piece}`. Physics, buoyancy (PHY-11), blasts, saving and late
  join treat it like any other body; nothing special is hashed. Density is mass divided by
  hull volume times the structure's scale, so the piece weighs what the file says.
- **Hulls from game meshes, not files.** Reading the model per freed body cost 9 ms for 100
  pieces; the stored `mesh:structure:...` hull brings it to 2.5 ms.
- **Caps**: `StructureLimits {freed_per_tick: 64, freed_max: 512}`. Pieces past the tick cap
  are removed (event why `cap_tick`), never queued, so the cost of a tick is bounded; past
  the total cap the oldest freed pieces (lowest ids) are despawned (`cap_all`).
- **Standing structures are checked only when they change**: the system looks at
  `Changed<Structure>` and `Changed<Transform>` entities, and does a full pass only when a
  request is waiting, an entity came on, or the physics body count moved. A scene of 1,000
  houses that nothing touches adds 0.001 ms a tick over 1,000 plain fixed boxes
  (`structure_budgets`, release, budget 0.05 ms).

## Consequences

- Budgets: `STRUCTURES_1000_ADDED_MS` 0.05, `STRUCTURES_FREE_100_MS` 6.0 (cloud container,
  no GPU); stability mode `structures` (p99 0.65 ms over 216,000 ticks).
- A freed piece can be picked up, scripted or saved like any entity; deleting it does not
  give it back to the structure.
- Not checked: a headset frame with 100 freed pieces drawn (no GPU run).

## Addendum 2026-12-12: the same hashes on Windows

The broken house's hash differed on Windows from tick 301, in a freed post's spin. Rapier
turns an inertia matrix into principal axes with glamx's closed-form solver, which calls the
C library's `acos` and `cos`; glibc and the Windows runtime round those differently now and
then. Cuboids, balls, capsules and cylinders never reach it (their inertia is diagonal by
formula), but convex hulls, triangle meshes and compounds do. `engine-physics`
`steady_mass.rs` now works out those shapes' mass, centre and principal axes itself, with
sums in `f64` and Jacobi rotations (`+ - * /` and `sqrt` only), and every collider of those
shapes is weighed through it (`conv::weigh`, `conv::reshape` on a reload). Only the
broken-house scenario's hash moved; the determinism hash set now includes `structures`.
