# 0966: Drawn water shares the heights of its rims

Date: 2026-12-28. Status: accepted. On decisions 0439 (fluid surfaces) and 0868 (hold).
Focus 4 (graphics).

## Problem

Moving water looked cut into squares from low over it, most of all in a headset:

- a fine tile averaged only its own cells at its rim, so two tiles met up to 22 mm apart in our
  test, with nothing over the gap;
- a tile and the coarse chunk beside it met up to 10 mm apart. A skirt half a coarse cell deep
  hid that, but its dark walls showed through the water as a square round the tiles;
- a chunk drawn anew stood off from one that was held (`FluidSurfaceHold`) or still waited its
  turn (`chunks_per_tick`), up to 9 mm.

## Decision

On a flat field, with or without a hold:

- **Tile beside tile.** A corner on the rim averages the cells of the tiles beside it too, in the
  same order from both sides, so both get the same bits.
- **Drawn beside not drawn.** A piece that is rebuilt takes the heights its neighbours were last
  drawn at along the shared rim, when those are within the hold (without one: when they are the
  same). A neighbour that stands further off is rebuilt in the same tick. Chunks built past
  `chunks_per_tick` for that are taken off the next tick's.
- **Tile beside coarse water.** The tile's rim lies on the straight line between the chunk's
  drawn corners. The difference eases out over four cells inside the tile. When the chunk is
  drawn elsewhere the tile is rebuilt.
- **Skirts** hang only from a side that cannot meet the coarse water: where the two are more
  than 0.1 m apart, a film high on a slope beside a pool below.

Refused: clear or shorter skirts. The gaps between tiles would stay.

## Results

A pool of 128 x 128 cells of 1 m with tiles of 4 m, water poured into it for 300 of 400 ticks.
Widest gap in millimetres, before and after:

| | chunk, chunk | tile, tile | tile, chunk |
|---|---|---|---|
| no hold | 1.8, 0 | 22.3, 0 | 10.0, 0 |
| hold 2 mm | 1.9, 0 | 22.3, 0 | 9.8, 0 |
| hold 2 mm, one chunk a tick | 9.0, 0 | 22.3, 0 | 9.8, 0 |

While that pool is stirred, building the surface takes 7 % more instructions, 5 % with the
hold: about 0.3 to 0.4 million a tick on one thread. At rest it does nothing.

## Limits

- Round worlds keep what they had, apart from tiles on one face now meeting at the same bits.
- Chunks far from the eye that are drawn at different levels of detail can still differ along
  their rim, and so can a tile and a chunk beside it more than two chunk sides away.
- Drawing only: state hashes do not change. Pictures with fine tiles do.

## Tests

`crates/engine-fluid/tests/draw.rs`, `chunks_and_tiles_meet_without_a_gap_while_water_moves`:
every rim over 400 ticks, with and without a hold, with 32, 2 and 1 chunks a tick, and no skirt
on tiles in open water.
