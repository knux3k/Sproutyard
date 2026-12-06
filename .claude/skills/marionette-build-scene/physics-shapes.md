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
