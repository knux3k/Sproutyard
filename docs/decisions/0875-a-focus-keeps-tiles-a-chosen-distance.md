# 0875: A fluid focus can keep tiles open only a chosen distance past its radius

Date: 2026-12-25. Status: accepted. On decision 0481 (PHY-9). Focus 3 (performance).

## Problem

A fine tile opens when a `FluidFocus` is within its radius and stays open while one is
within its radius plus one tile side. That margin stops tiles flickering open and shut
when a moving focus crosses a tile's edge. A focus held still in the middle of one tile
(a single tile kept along a dam, a well) therefore keeps all eight neighbours open once
anything has opened them, for example a focus that passed by. Those tiles keep stepping,
and every tile next to a busy tile steps too, so a few held tiles can keep a dozen open.
A game measured 12 tiles open with 4 foci, against about 6 needed, at roughly 0.11 ms per
stepped tile.

## Decision

A new component, `FluidFocusKeep { m }`, on the focus's entity sets how far past its
radius the focus keeps tiles, in metres (negative counts as 0). With `m` 0 a focus keeps
only the tiles it opens itself, and the other tiles close `keep_ticks` after the last
focus that wanted them leaves. Without the component nothing changes: the margin stays one
tile side.

It is a separate component rather than a new field on `FluidFocus`, so scenes saved
before still load.

## Tests

`crates/engine-fluid/tests/fine.rs`,
`a_focus_that_keeps_only_its_own_tile_lets_its_neighbours_close`: a held focus of 5 cm and
a wide focus open a block of tiles, then the wide focus leaves. Without the component the
held tile's neighbours stay open. With `m` 0 only the held tile stays. The volume is exact
in both cases.
