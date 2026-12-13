# Physics shapes: compound bodies, offsets, terrain, concave props

Decisions 0475 and 0476. All of it is scene data; check it with `observe_raycast`,
`observe_overlap` and `observe_shape_cast`.

- **One body from several colliders** (a table, a car with wheels as boxes): give the root a
  `RigidBody` and put a `Collider` on child entities (`ChildOf`, any depth) that have no
  `RigidBody` of their own. Each joins the nearest body above it, where its `ChildOf` places
  it, and adds its `density` to the body's mass. The root may have no `Collider` of its own.
  Rays, overlaps and `collision_started` name the part that was hit. Change a part's
  `ChildOf` at run time to move it, hand it to another body, or detach it (it then stays as a
  fixed collider where it is). A part under a character stays a separate collider.
- **A collider off the entity's origin**: `ColliderOffset { translation, rotation }` beside the
  `Collider` (translation scaled with the entity like the shape). A character capsule with
  `translation.y` = half its height plus radius has its origin at its feet.
- **Terrain**: the shape HeightField (`heights`, `size`) on a fixed (or kinematic) collider,
  centred on the entity: `size.x` by `size.z` metres, heights 0 to 1 times `size.y`.
  `heights` is a greyscale PNG next to the scene (16-bit for smooth slopes; rows along +Z,
  columns along +X) or `mesh:<name>` for a game mesh made with the grid helper of game meshes (vertex y as
  metres, times `size.y`; rebuilt when the game stores the mesh again). 2D reads the first row.
  Not on a dynamic body.
- **A concave prop that moves** (cup, crate, chair): the shape ConvexParts (`model`,
  `max_parts`) splits the model into at most `max_parts` convex pieces (1 to 64; 4 to 16 is usual) when the
  body is built. A ConvexHull fills hollows; a TriMesh is for fixed geometry only.
- `observe_overlap` and `observe_shape_cast` take a ConvexParts shape too.

## Wind and blasts

Decision 0479. All opt-in: a scene with no `Wind`, `WindZone` or blast behaves as before.

- **Wind of the scene**: resource `Wind { direction, strength, gustiness }` (direction is
  scaled to length 1; `strength` in m/s, a breeze 5, a gale 20; `gustiness` 0 steady to 1
  from none to twice the strength). Every dynamic body is pushed by drag: acceleration goes
  with exposed area over mass, so light, broad things blow away first and heavy ones barely
  move. Bodies are pushed at their centre; they are not turned.
- **Wind zones**: component `WindZone { half_extents, velocity, replace }`, an axis-aligned
  box at the entity's translation. Bodies inside get `velocity` (m/s) added to the wind, or
  instead of it with `replace` (lowest scene id of overlapping replacing zones wins).
- **Blasts**: `engine.blast(at, radius, impulse, { falloff, lift })` in a script, or the
  operation `physics_blast` on a session. Bodies whose centre is within `radius` get
  `impulse` N s at the centre away from `at`, less toward the edge (`falloff` `linear`,
  `sharp` or `flat`; `lift` tilts the push upward). Applied in the next physics step, bodies
  in id order, blasts in the order asked.
- Rust code reads the wind with `engine_core::wind::wind_at(world, point)`; a weather module
  writes the resource.
- The engine's example scene `wind` shows all three.
