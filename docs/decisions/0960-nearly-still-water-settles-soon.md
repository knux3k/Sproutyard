# 0960: Nearly still water comes to rest soon under a switch

Date: 2026-12-26. Status: accepted. On decisions 0477, 0481 and 0896. Focus 3 (performance).

## Problem

A sunk stone (`FluidBlock`) in fine tiles over 4 m cells kept its water stepping for 8,000 to
22,000 ticks after it fell in. Nothing was left to see: the coarse water round the tiles
traded trickles of a few cubic centimetres a step, differences in level of some micrometres.
A 4 m cell counts heads down to 4 micrometres as a slope, and only viscosity slows it. Each
cubic centimetre that crossed into a fine tile woke the tile.

## Decision

A component on the field's entity, `FluidSettle { level_mm, speed_mm_s }` (0.1 and 1.0 by
default), off unless a game adds it. In the coarse grid, a flow no faster than `speed_mm_s`
over a head of at most `level_mm` from cell to cell takes no pull and halves each step.

- Both limits are needed. By the head alone, the crest of a wave (level, but fast) would be
  stopped too.
- On faces of cells that a fine tile owns, the head limit is at least the fine threshold times
  `ratio`. Fine water at rest may stand that far off level over one coarse cell, and with a
  smaller limit a current could go round through tile and coarse water without end (seen in a
  trial with 3 mm/s).
- Fine tiles keep their own rule. With the coarse water still, they rest on their own.
- Volume only moves by `out`, as before, so it stays exact. The limits are whole numbers made
  once from the component, and the step has no new state to save.

Rejected: a larger `still_um` for every field. It moves the hash of every water scene and
damps waves by their crests.

## Limits

- Very low waves end sooner. In a channel 2 m deep, 200 m from a hump of water: 5 cm and 50 cm
  humps stand as high as without it (1 % and 8 % off), a 2 cm hump a third lower, a 1 cm hump
  does not arrive. A lower `speed_mm_s` keeps lower waves and rests later.
- Water at rest may stand 0.1 mm a cell off level, and up to 0.7 mm between tiles. A source of
  20 litres a second stands 1.8 mm high over its cell instead of 0.5 mm.
- Adding it to a field changes that field's hashes.

## Results

Release, four cores. A sea of 512 x 512 cells of 4 m, 2 m deep, in four bands, one stone in a
cross of five tiles of 16 x 16 fine cells: 1.4 to 1.6 ms a tick for about 8,000 ticks without
it; at rest within 1,500 ticks with it, then 0.025 ms. A round pond 160 m wide, one or three
stones that touch, five places: at rest after 580 to 1,840 ticks instead of 8,000 to 22,000.
In a trial of 78 places and levels every one came to rest, the last after 3,352 ticks.

## Tests

`crates/engine-fluid/tests/settle.rs`: ponds round stones rest within 3,600 ticks (and one
without the component does not), waves of 5 and 50 cm, a slow source, and the same bytes on
one and four threads and after a load. A scratch test left in `tests/zz_deep.rs` is removed.
