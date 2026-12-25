# 0907: The cells hook keeps its near cells while their inputs stay the same

Date: 2026-12-25. Status: accepted. On decisions 0373 (reading ahead) and 0377 (the hook's
order). Focus 3 (performance).

## Problem

The between-tick hook of `engine-cells` (`stream::run`) rebuilt the cells near the anchors on
every run, also while every anchor stood still and nothing in the grid changed:

- `reach`: the wanted and kept sets, a `BTreeSet` each, from a distance test of every cell in
  each anchor's square.
- A third `BTreeSet` of the live and arriving cells, only to subtract it from the wanted set.
- With background reads on (windowed and headset runs): the ring one cell wider through
  `reach` again, copied to a list and sorted by distance to the nearest anchor.
- `refresh_view`: a new `CellView` (two more sets, the anchors, a copy of the bands) and a
  new `CellFrame`, put into the world each run.

## Decision

- The near cells (`stream::Near`: wanted, kept, and the read-ahead ring and its order once
  asked for) are kept in `CellCache` with the inputs they were made from: every anchor's id,
  place and `radius`/`keep` as bits, the cell side as bits, and the face grids. A run whose
  inputs are the same takes them; any other run makes them again. They are a function of
  those inputs alone, so the skip depends on simulation state only, never on time, and a
  run that takes them does exactly what a run that rebuilds them does.
- Wanted cells to ask for are those of the wanted set that are neither live nor arriving,
  found by the binary searches the hook already has, in the same (x, z) order.
- `CellView` is built again only when it differs from what the inputs would give (cell side,
  bands, anchors, faces, live and arriving cells); `CellFrame` is put in only when its value
  changes.
- Exact places, not the anchor's cell, are the key: the wanted set depends on the distance
  from the place to each cell, so it can change inside one cell. A walking anchor rebuilds
  every tick as before.

## Measured

`cargo run --release -p engine-cells --example stream_ticks -- 3000 3000` (the hook alone, a
30 x 30 grid of 40 m cells, radius 200 m, keep 50 m; shared cloud container, no GPU), five
alternating runs of each build: standing, median of medians 30.7 us a run (spread 24.1 to
31.0) before, 22.5 us (17.7 to 29.6) after; walking 33.1 us (25.9 to 33.2) before, 33.4 us
(26.2 to 43.3) after. With background reads on, standing: 50.4 us (40.0 to 50.5) before,
25.3 us (19.9 to 25.5) after. Allocations (valgrind dhat, 500 and 1500 ticks, difference):
standing 244 blocks and 33.6 KB a run before, 177 blocks and 24.5 KB after; walking 312 blocks
before, 301 after. The rest are bevy query states built by `world.query` on each run and the
hook's resources taken out and put back.

State hashes of the cells examples (world cells, far walk, far scale, round world, crowd)
are the same before and after; the drift hash is unchanged.

## Checked by

`stream::tests::skipping_unchanged_near_cells_gives_the_same_ticks`: one world keeps its near
cells, the other rebuilds them and its view on every tick; state, view, frame and state hash
are equal on every tick while standing as cells arrive, walking over a cell edge, after a
radius change, after a bands change, and after both load the same save.
