# 0476: Concave models as convex parts

Date: 2026-12-06. Status: accepted. Package PHY-4. Focuses 1 (modularity), 3 (performance).

## Context

A dynamic body could have a primitive, a `ConvexHull` of a model, or nothing concave:
`TriMesh` is for fixed geometry. A cup, a U-shaped crate or a chair as a convex hull fills
its hollows.

## Decision

Shape `ConvexParts { model, max_parts }` (1 to 64, `MAX_CONVEX_PARTS`): the model (same forms
as `ConvexHull`: a built-in, a glTF file, `mesh:<name>`) is split into at most `max_parts`
convex pieces when the body is built, with parry's V-HACD (default settings, voxel resolution
64, exact hulls of each piece's own vertices), and becomes one Rapier compound collider.

- **Same on every machine.** The brief asked to check this before relying on it. parry's
  V-HACD uses only `+ - * /` and `sqrt` on `f32` in a fixed order, no hash maps, no threads
  and no transcendental functions, and Rust does not fuse multiply-adds unless asked, so the
  same input bits give the same pieces. `tests/collider_shapes.rs`
  (`the_convex_split_lands_the_same_everywhere`) pins the state hash of a U-shaped body
  falling onto a floor; it ran on Linux here and runs on Windows in the full suite after the
  merge. If Windows ever disagrees, the split moves to an offline operation that stores the
  pieces next to the model (the brief's fallback), and this record is replaced.
- **Cache by content.** A split costs milliseconds for a small mesh and can take seconds for
  a large one, so finished splits are kept in a process-wide list of at most 16, keyed by an
  FNV-1a hash of the scaled vertices' bits, the triangles and `max_parts`. A hit is one
  reference count. Snapshots carry the built compound like any shape, so a restore does not
  split again.
- **Errors.** A model without triangles, with a non-finite point, or one V-HACD returns no
  piece for is refused with `physics.shape`. 2D refuses the shape with the other 3D-only
  shapes.
- **Queries** take it as a shape (`observe_overlap`, `observe_shape_cast`).

## Rejected

- A disk cache of splits: one more file kind to bound and invalidate for a cost that is paid
  once per process per mesh. Revisit if a game's load time shows it.
- Exposing V-HACD's settings: `max_parts` is the one a game tunes; the rest stay internal
  until a model needs them.
