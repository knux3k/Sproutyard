# 0865: A fluid step leaves out dry neighbour chunks water cannot reach

Date: 2026-12-24. Status: accepted. On decision 0477. Focus 3 (performance).

## Problem

A coarse step visited the awake chunks, their eight neighbours (set A, new outflows), and
the neighbours of those (set B, water taken off and added), wet or not. A pond or a stream
in open dry land kept a block of mostly dry chunks stepping: with a pond over four awake
chunks, sixteen were stepped, and the dry ones were about half the step's time.

## Decision

`Grid::step_sets` builds the two sets from what can change:

- Set A: the awake chunks and their wet neighbours. A dry chunk that is not awake has no
  outflows, and a dry cell's new outflows are zero, so pass A over it changes nothing.
- Set B: set A, its wet neighbours, and a dry neighbour only where a chunk of A has a wet cell
  on their shared edge (on a round world, any chunk across a face edge from a chunk of A
  that holds fluid). Water crosses a chunk edge only from a cell on it, so a dry chunk with
  no wet cell facing it receives nothing, and pass B over it changes nothing.

Each chunk is looked at once per step, and only if it is a candidate. Results are the same
bytes as before; `always_awake` (every chunk stepped) still gives the same bytes.

## Results

Measured in a release build on 4 cores: a 1 km field with a walled 64 m pond, two moving
pours, and the coarse step every 4 ticks, with no tiles and no surface. At 8 m cells the
average went from 0.19 to 0.09 ms a tick. At 4 m cells it went from 0.40 to 0.29 ms a tick,
and p99 from about 2 to 1.5 ms. Chunks stepped per coarse step fell from 16 to 4.

Tests: `skipping_dry_neighbour_chunks_gives_the_same_bytes_as_stepping_every_chunk`
(`tests/fluid.rs`: water crossing from the middle chunk into dry ones and on to the far
edge, compared byte for byte with every chunk stepped, and fewer chunks stepped early on).
`a_river_through_a_corner_gives_the_same_bytes_with_dry_chunks_left_out` (`tests/round.rs`:
across face edges and a corner).
