# 0438: Measure models by their bounds

Date: 2026-12-03. Status: accepted. Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

## Context

`scene_measure` and `entity_align` `Ground` (decision 0435) knew the size of a collider or a
built-in shape only, so an entity with a glTF model counted as a point.

## Decision

- `marionette_assets::load_bounds(asset, base_dir)` returns the box around every triangle mesh
  of a model, each node's transform applied. It opens the glTF and its vertex buffers and
  decodes no image, so it costs a fraction of `load_model`. A skinned model is measured at rest
  pose, before any clip moves it, and `scene_measure` says so (`pose: "rest"`).
- In `blockout.rs` a `Models` table reads each distinct model file of a call once (bounded by
  the entities the call looks at; `entity_align` reads only the entities it moves). A file that
  does not load stays a point, as before. Assets are looked up beside the scene file, the way
  the engine loads them. A `Collider` still wins over the model for an entity that has both.
- The model box is turned and scaled as the collider boxes are: its eight corners, so a
  rotated model's box is the box around the turned box, never smaller.
- `Ground` now casts from the centre and the four footprint corners and takes the shortest
  drop, so a box on a slope rests on the highest ground under it instead of sinking its
  uphill edge in. On flat ground the result is the same as the one centre ray.

Focuses: no scene format, hash or hot loop changes; the cost is one file read per distinct
model per call, with no cache kept between calls (nothing to bound).
