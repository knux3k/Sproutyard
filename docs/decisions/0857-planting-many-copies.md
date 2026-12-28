# 0857: Many scatter copies are planted in one call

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

Results, state text and hashes of the existing calls are unchanged.

## Limits

- `spacing` looks at one scatter; ask `occupied` with 0 for the others.
- Added rows are searched one by one within the cells under the circle.
- With colliders each touched cell's bodies are still compared, and each new body costs its
  making. A scatter at the 4,096 collider cap looks over all its cells once per call, and
  once per copy with `plant`.

## Proof

`crates/engine-scatter/tests/state.rs` (one call against one by one, searches against a look
at every row, spacing) and `scatter_planting_budgets`.
