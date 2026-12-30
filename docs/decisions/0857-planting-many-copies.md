# 0857: Many scatter copies are planted, or taken out, in one call

Date: 2026-12-26. Status: accepted. On decisions 0581 and 0855.

## Context

A game that plants some hundreds of copies in one tick paid for each one twice: `near` to see
that the spot is free looked at every row of the cells around it and computed each planted
row's height, and `plant` drew its whole cell again, computing those heights once more.

## Decision

- `ScatterAccess::plant_many(world, scatter, rows, spacing)` plants a list and updates each
  touched cell once. Each entry of the answer is the new row's id, or `None` when `spacing`
  is above 0 and a row of this scatter stands within that many metres across the ground, rows
  earlier in the same list included. One bad row is an error and nothing is planted.
- `ScatterAccess::occupied(world, scatter, points, radius)` answers only whether each point
  has a row within the radius (0: every scatter with a state).
- A computed copy stays in its own square of the placement grid, so both, and `near`, look
  up only the squares under the circle. Added rows are compared by their stored position;
  their height is computed only for the ones returned.
- Over a ground surface `plant` and `plant_many` compute only the new copies. Over a collider
  surface the cell is drawn again, since colliders move without the scatter being told.

- `ScatterAccess::take_many(world, registry, scatter, rows)` takes rows out as that many
  `take` calls would, drawing each touched cell and its colliders once. Each entry of the
  answer is the entity's id or why that row stayed (not there, or its stage needs a prefab the
  caller cannot spawn); the others are taken all the same. A row listed again is not there the
  second time. Entities are made in the order asked, so ids and state match single takes.

Results, state text and hashes of the existing calls are unchanged.

## Limits

- `spacing` looks at one scatter; ask `occupied` with 0 for the others.
- Added rows are searched one by one within the cells under the circle.
- With colliders each touched cell's bodies are still compared, and each new body costs its
  making. A scatter at the 4,096 collider cap looks over all its cells once per call, and
  once per copy with `plant`.

- A call of `take_many` still makes one entity per row, which is most of its cost without
  colliders. Taking a planted copy with a collider also re-keys the bodies of the planted
  copies after it in its cell; one call does that once, single takes do it every time.

## Proof

`crates/engine-scatter/tests/state.rs` (one call against one by one, searches against a look
at every row, spacing, taking), `scatter_planting_budgets` and `scatter_taking_budgets`.
