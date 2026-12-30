# 0962: Fine water closes when its ground unloads

Date: 2026-12-27. Status: accepted. On decisions 0652 (coarse ground), 0719 and 0889.

## Problem

Fine tiles read the loaded ground. When a ground tile unloaded under an open fine tile, each
fine cell on it became a wall, and its water stayed in it. A wall's height is a stand-in of
1,000 km, so that water had a head of 1,000 km and was all pushed into the sea beside it. A
still sea 40 m up fell to 27 m next to the tile and rippled for seconds. The volume was
exact all along. A focus over ground that was not loaded opened such a tile at once, and a
coarse field with cells finer than the ground answers unloaded did the same with its own cells.

Stepping water before ground hid it: the list of changed ground is cleared at the end of the
tick, so the water was never told.

## Decision

- When ground under an open fine tile changes and some of it is there but not loaded, the tile
  closes into the coarse cells, as when its focus leaves. Their ground is the same whatever is
  loaded (0652). "There but not loaded" is a place with no height for the tile's own cells and
  one for the coarse cells. Ground past the edge of the terrain is a wall for both, as before.
- A tile does not open over such ground. It opens in the tick the ground is there. The
  tile's four corners are asked first, so a focus that waits costs a few point reads a tick.
- A cell that is a wall sends nothing out. Water whose ground went, with no coarse ground to
  fall back on, is held where it is and flows again when the ground is back.

The order of the ground and fluid sets stays as 0889 has it.

## Limits

- The coarse bed differs a little from the fine one, so a sea over hills moves when a tile
  closes, as it always has: 4 cm on a bed with 12 m hills, nothing on a flat one.
- Water that is held is a wall to the water round it until its ground is back.
- A tile with more fluid types over one coarse cell than the field has layers cannot close; its
  water over unloaded ground is held.

## Hashes

State hashes move only in runs where ground unloads under open fine tiles or under water in
coarse cells without coarse ground, or a focus is over ground not loaded.

## Tests

`crates/engine-terrain/tests/fine_water_streams.rs`: a still sea while the ground leaves and
comes back, on a flat and a hilly bed; coarse cells that lose their ground; the same bytes on
one and four threads and after a load.
