# 0425: Cylinder, cone and capsule meshes, and a warning for box characters

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

## Context

Colliders can be capsules and cylinders but the built-in meshes could not, so a character was
a stretched sphere over a capsule collider (gap G10). A character with a sharp `Cuboid`
collider drags on flat ground and nothing said so (gap G14).

## Decision

- `primitive:cylinder` (radius 0.5, height 1), `primitive:cone` (same box, base down) and
  `primitive:capsule` (radius 0.5, straight part 1, total height 2), all along Y, with normals
  and UVs, 32 segments (capsule: 8 rings per end). `primitive:capsule:<radius>:<half_height>`
  takes the collider's two fields, since scaling would bend the round ends. Bad numbers
  (zero, negative, not finite, over 10000) make the name unknown, which `load_model` reports
  with the list of shapes. Existing shapes and every hash and reference image are unchanged.
- `crates/marionette-agent/src/lint.rs`: cross-component checks returning warnings.
  `scene_validate` shows them under `warnings` (absent when empty); `project_validate` lists
  them in each file's `diagnostics` while `ok` stays true. First check:
  `physics.character_cuboid`, fix "use RoundCuboid or Capsule". TLS-4 adds checks there.

## Four focuses

Modularity: one function per check, one line in `lint`. Context: a warning names the fix, so
an agent does not need a screenshot or a search. Performance: meshes are built once per load,
small (a capsule is 594 vertices); lint runs only in validate operations. Graphics: smooth
normals on the cone and capsule; the cone apex has one vertex per segment so the slope stays
smooth.

## Proof

Unit tests pin counts, bounds and outward faces; a convex hull of each new shape rests on a
floor; both the bad and good lint case are tested through the operations; example scene
`primitives` has a reference image and a stability mode.
