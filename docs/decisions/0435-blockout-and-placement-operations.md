# 0435: Blockout and placement operations

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

## Context

An agent built a level one `entity_create` at a time, with four components to spell out for
every box, and could not tell where things were without a screenshot.

## Decision

A new file `crates/marionette-agent/src/blockout.rs` with four operations, built on the edit
code (`apply`, so a refused edit changes nothing and a batch or session behaves as for any
edit). Each answers with a few numbers, never a per-entity diff, so an answer stays under
2 KB however many entities it touches.

- `blockout_add`: `Box`, `Ramp`, `Stairs`, `Cylinder` or `Wall`. `position` is the middle of
  the bottom face and `size` is metres, so a floor at y 0 needs no arithmetic. Every entity
  gets `Transform` (size is the scale of the 1 m cube or cylinder), `Model`, `Material` and a
  fixed `Collider` with the unscaled half sizes. A ramp is one rotated slab whose top face
  runs from the ground to the rise; stairs are solid steps; a wall may run to a point `to`.
- `entity_array`: `Line`, `Grid` or `Circle` copies with the next free ids and the name
  `<name>_<n>`; at most 5000 per call. A copy that follows a parent is refused.
- `entity_align`: `Ground` (a ray down from the bottom centre against fixed colliders in the
  scene data: cuboid, round cuboid, ball, cylinder, capsule), `Grid` snap, `Spread` between
  two points. What finds no ground is listed and not moved.
- `scene_measure`: bounds of an entity or of the scene, distance and gap between two entities,
  and what is near a point, nearest first and paged (at most 50 rows).

All three edits take `dry_run`, which runs the same change on a copy, checks it against the
schema and drops it. They read and write scene data, not the physics world, so they behave
the same on a file and on a live session and need no GPU. Sizes come from the `Collider` or
the built-in model; a glTF model counts as a point (its size is not read here).

No component or resource changed, no hash or reference image moved.

## Four focuses

Modularity: one file and four lines in `builtin_ops`; no new field anywhere. Context: a
200-entity level is 15 calls with answers of about 300 bytes (test
`a_200_entity_level_in_under_20_calls`), instead of 200 creates. Performance: one validated
edit per call; `scene_measure` is a single pass over the entities, and ground tests are
linear in the colliders per entity. Graphics: none changed; blockouts use the existing cube
and cylinder meshes.
