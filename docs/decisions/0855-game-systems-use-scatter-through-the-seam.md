# 0855: A game's systems work with scattered copies through the scatter seam

Date: 2026-12-24. Status: accepted. On decisions 0850 and 0581.

## Decision

- `engine-sdk` exports `ScatterAccess` with its request and row types and no feature. Its
  table already takes, puts, plants, stages, counts, finds near a point and along a ray, so
  nothing was added to it and the module's own `copies` functions stay internal.
- With `scatter`: the scene components and the types their fields need.

## Proof

`crates/engine-sdk/tests/game_plants.rs` plants, finds, restages and takes a copy on
`engine_sdk` names alone.
