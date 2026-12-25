# 0853: A game's systems move and read water through the fluid seam

Date: 2026-12-24. Status: accepted. On decisions 0850 and 0719 (fluid seam).

## Decision

- `engine-sdk` exports `FluidAccess` with no feature. It gains `flow` (top layer velocity at a
  point) and `ledger` (cubic centimetres of a type ever added and removed), the two reads a
  game's system lacked; both act on the field with the lowest scene id like the rest.
- An exact volume at one cell needs no new form: an area of radius 0 is the one cell under the
  point (a fine cell where a fine tile is open), and `add_cm3` and `remove_cm3` are exact there.
- With `fluid`: the scene components (field, fine tiles, air, sources, sinks, blocks, bodies)
  and `FluidLedger`. `FluidSurface` only draws and changes nothing in the simulation.

## Proof

`crates/engine-sdk/tests/game_water.rs` puts an exact volume in one cell, sees it flow and
reads the ledger, on `engine_sdk` names alone.
