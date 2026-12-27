# 0826: What rows with places of their own cost on a large area

Status: accepted (after NAV-8; numbers from the crowd block of decision 0820).

## Problem

A game sends 500 rows, each to a point of its own (`CrowdTarget::Point`), on a 512 m square
area with 1 m cells. Walking was affordable; three moments were not: the tile graph's first
build (147 ticks of about a millisecond, and one tick of 6 ms when the doorways were joined),
many rows sent at once (every route built the start's and the goal's tile again, cell by
cell), and any change of the area's cells (one obstacle moved 3 m rebuilt the whole graph for
147 ticks, and searches waited all that time).

## Decision

- A tile is plain when, on one floor of a flat grid, every cell is open with one weight and
  one cost percentage, no link joins two of its cells, and every step between two of its cells
  is allowed at one cost per kind (side, diagonal). A search inside a plain tile is a search
  over an open 8-way grid, whose least cost between two cells is the closed form
  `m * diagonal + (n - m) * side` (`m`, `n` the smaller and larger distance across). Plain
  tiles take their doorway costs, and a route its start's and goal's costs, from it. A quick
  look (weights, ground within one step, neighbours and edge lengths) decides most tiles; the
  rest are checked step by step. Tests compare the closed form with the search from every cell
  to every cell, and the quick look with the step-by-step check.
- Doorways are made per tile, in parallel, and joined as they are made; the whole build's
  work is spread evenly over its ticks (as many as before, so the tick a graph is used from is
  unchanged). The tile build no longer has a tick that joins everything.
- Obstacle stamps tell which cells they changed (`Surface::dirty_cells`, at most 65,536 a tick;
  every other change still means the whole area). Then the graph is made again only round
  them: doorways of the changed tiles and their neighbours, nodes and inner edges of those and
  theirs. Cells keep their nodes. Node numbers then depend on the build's history, so nothing a
  search returns may depend on them: tile node lists are in cell order and the graph A* breaks
  ties by (cost so far, deeper first, cell). A graph made again in part equals a whole build of
  the changed grid (test), so a restored world, which builds whole, runs on the same.
- A row sent to a point it already stands at (within `arrive_distance`) arrives in the next
  tick, without a search or the graph.
- `Grid::flat_ij` casts instead of calling `floor`: the two differ only below zero, where both
  clamp to 0 (test over edges, signs, NaN and infinities).
- `Jobs::map_chunks_when` runs a batch on the pool only when its caller says it is worth it.
  Crowd steering goes to the pool from 1,024 near rows; route searches when two or more cross
  tiles; inner edges when a tile needs its searches. Waking the pool costs about 27 µs a call on
  the cloud container, more than 500 rows' steering saves.
- A save made after a load and before a tick keeps the restored graphs' ready ticks
  (`graphs_restored`); it dropped them before, so a second restore used its graph later.
- A save made while a part of a graph is being made keeps that part's tiles, after the rest of
  the crowd's bytes: a further change folds them in, so a restored world that built its graph
  whole at once waits as long for the next graph as the world it came from. A build counts as
  under way until its `ready_at`, which both know.

Results: the routes' tie-breaking changed, and rows sent where they stand arrive sooner, so
hashes of scenes with own targets move once. Thread count and snapshots still never change
them (tests).

Rejected: a cache of tile tables between routes (about 20 MB for a 512 m area, and the closed
form needs none on open ground); looking ahead less often in `route::aim` (changes where every
walking row steers, and walking was already the bar); re-searching only some rows after a
change (every row still searches again, as before, 8 a tick).

## Cost

`cargo test --release -p engine-nav --test crowd_cost -- --ignored --nocapture`, 500 rows,
crowd time a tick in ms, p99 / worst, on 4 shared cloud cores (main 1263729 before, this
change after), 4 threads then 1:

| Phase | Before | After |
| --- | --- | --- |
| Sent to where they stand, graph built | 1.37-1.51 / 4.9-5.4; 1.21-1.23 / 4.6-5.0 | 0.45-0.57 / 0.53-0.60; 0.24-0.29 / 0.31-0.37 |
| Sent across, routes found | 1.39-1.48; 1.55-1.67 | 1.14; 0.86-0.99 |
| Walking (the bar) | 0.95-0.96; 0.60-0.62 | 0.54-0.57; 0.59-0.66 |
| Walking, a far post moved 3 m | 1.85-2.11 / 5.8; 1.74 / 5.2-5.8 | 1.13-1.29 / 1.13-1.30; 0.92-0.95 / 0.93-0.98 |

The moments when routes are searched still cost more than walking: 8 searches a tick at about
30 µs each there. `CrowdRouteSettings::searches_per_tick` trades that for how soon rows set out.
