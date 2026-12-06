# 0554: Placing generated assets without measuring

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity), 2 (tokens), 4 (graphics).
Roadmap package AST-9. Closes the rest of gap G6 (PROOF-SCENES.md).

## Context

A generated sprite comes on a padded canvas and a generated model floats, sits off center or
faces any way. Every proof game wrote a hand-measured `SpriteRegion` per sprite and a
`ModelPlacement` per model: numbers an agent found by looking at pictures, which go stale
whenever the art is regenerated.

## Options

1. Document how to measure. The agent still spends tokens and guesses.
2. Measure in post-processing and only report the numbers. The agent still copies them and
   works out the fit to its collider.
3. Measure in post-processing, normalize what can be normalized in the file itself, and let
   `generate_run` write the scene components from the measurement and the entity's collider.

## Decision

Option 3.

- Images report `opaque_bounds` (pixels with alpha 16 or more) when some pixel is
  see-through. Models report `size`, `ground_contact` (the footprint of vertices within 2 % of
  the height above the ground) and `facing`. Built steps carry these as `measured`, also when
  up to date (read back from the provenance record).
- A model's front is turned to -Z (the engine's forward, `CharacterController.move_forward`)
  only when the recipe says where the provider's front points (`model.facing`). Without it
  nothing turns, so models already built and placed keep their look.
- `generate_run` `place` writes `Sprite` and `SpriteRegion`; `Model` with a `ModelPlacement`
  that stands the model's origin (bottom middle, from normalization) on the bottom of the
  entity's collider box, sized by `fit` (`contain`, `stretch`, `height`); the recipe's own
  collider (`model.collider`: `box` with a `ColliderOffset`, or a convex hull or pieces of a
  copy reduced to 1,000 triangles) when the entity has none; `MaterialTextures` for a texture
  set; the scene's `Environment` for an environment image. The math is pure functions in
  `crates/marionette-generate/src/place.rs`; scene reading and writing goes through
  `entity_update` and `resource_set`, so edits are validated like any other.
- The mock provider gained `mock-sprite` and `mock-figure` model names (padded subject,
  off-center body with a nose) so the whole path is tested offline; other mock outputs are
  unchanged byte for byte.

## Consequences

The tool listing grows: `place` and the new recipe fields add about 5,050 bytes to the full
listing and 2,050 to the lean one after their field notes were cut to a few words each. The
pinned limits in `crates/marionette-agent/tests/output_budget.rs` go from 375,000 to 380,000
(all) and 190,000 to 194,500 (all lean; other operations merged the same evening left it at
191,963 with all features); core is unchanged, as no generation operation is in
it (decision 0657 asks for a record of every raise).

An ops file that builds and places generated art holds no measured number
(`examples/placed-assets.ops.json`). Facing cannot be measured from a mesh: a recipe has to say
it, or a placement passes `turn`.
