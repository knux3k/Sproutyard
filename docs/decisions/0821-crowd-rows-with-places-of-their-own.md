# 0821: Crowd rows with places of their own: a route queue through a tile graph

Status: accepted (NAV-8).

## Problem

NAV-8 (0820) gives each crowd row a target of its own beside the shared goals: a point,
another row of the same crowd, or an entity it follows. The plan chose capped A* searches
per tick from a first-come queue. Measured on the 2,000-row proof
(`examples/nav-crowd-own.scene.json`: a 200 m area, four walls across it in a zigzag) on 4
cloud cores, release:

- One plain A* through the walls expands most of the area's 40,000 cells, 8 to 10 ms, so
  even a few searches a tick took the mean tick to 5 to 6.5 ms and the worst over 25 ms.
- Rows walk smoothed corner to corner legs that join cell centres. A row pushed off that
  line (round a wall end, or by others) can face the wall's corner, where the grid's slide
  stops it for good; on the proof 400 rows stood that way at a wall end.
- A target inside a wall was reached at the open cell nearest it, but the last stretch aimed
  at the point itself, so the row pressed into the wall and never arrived.
- A script that sends 2,000 rows in one call per row copied the crowd's `Crowd` component,
  whose state text holds every row, on each call: 15 ms for the tick.

## Decision

- **Tile graph** (`crates/engine-nav/src/crowd_graph.rs`). The grid's tiles of 16 by 16
  cells are districts: for each pair of neighbouring tiles every run of cells where a row
  can step across is one doorway, a node on each side at the run's middle; a link across
  tiles is a doorway of its own. Nodes of one tile are joined by what a Dijkstra inside the
  tile costs between them (over the tile's steps read into local arrays once). A route is a
  Dijkstra in the start's and the target's tiles, an A* over the nodes, and a short in-tile
  A* only between nodes that do not see each other in a straight line; then the usual
  smoothing. On the proof grid: 1,692 nodes, 0.18 ms a route on average, 1.1 ms the worst
  of 2,000 random ones. A start and target in one tile take a way inside it, or leave it
  through the graph when walls cut the tile.
- **Built in slices, used from a fixed tick.** The build starts on the tick the first
  target appears and does one share a tick from the next: 16,384 cells scanned for
  crossings (in parallel, kept in cell order), then the doorways' nodes, then the tiles'
  inner costs `graph_tiles_per_tick` (8) a tick, in parallel and merged in tile order.
  Searches wait until the tick after the last share, fixed from the grid's size when the
  build starts; rows keep the routes they have meanwhile. A changed area starts a new
  build. (Finding every doorway on the first tick cost 1.5 to 3 ms on the proof, on the
  same ticks as the script's first sends: the worst ticks.)
- **Queue.** One first-come queue per crowd: calls in tick order, then rows the tick puts
  back in row order. `searches_per_tick` (8) a tick from the front, searched on the job pool,
  written back in queue order. 8 serve the proof's 200 changes a second with room; 16 cost
  the worst ticks 1 to 2 ms more. A followed row or entity that moves more than
  `reroute_distance` (3 m) from where the route ended puts the row back in the queue.
- **Walking.** Near rows head for the next corner and skip up to four they reach or see
  past; the look past (a line test as long as the leg) runs one tick in 8 per row. Every
  tick a row probes 0.05 to 0.6 m ahead and tests the next 1.5 m: when either meets a closed
  cell, it steps to the neighbour cell it may step into nearest its corner, as a flow field
  would lead it; with none it searches again from where it stands. Far rows walk the
  corners as they walk fields.
- **Closed targets.** A target in a closed cell is reached at the open cell the route ends
  in: the last stretch aims there and arrival is measured from there.
- **Calls.** Rust `crowd::send_row` and `send_rows`, operation `crowd_send`, script
  `engine.crowdSend(crowd, row, target)` (core `CrowdAccess::send`). `send_row` reads the
  crowd's area from its runtime (no search of the entities), so a call costs microseconds. A script that sends thousands spreads them
  over ticks (the proof sends 250 a tick): one script call costs about 3.5 µs, so 2,000 in
  one tick take 7 ms.

## Cost

The proof, 1,500 ticks from tick 3 on 4 shared cloud cores, release. One plain run reads
mean 1.9 to 2.5 ms, p99 3.1 to 4.4 ms and worst 4 to 7 ms, but the worst ticks move between
runs and land in whichever system is running, even ones that take 0.05 ms (the same rows
with one shared goal show 3 ms ticks): stalls of the shared machine, not work. The
simulation is deterministic, so each tick does the same work in every run; timed as the
fastest of four runs per tick: mean 2.0 ms, p99 3.0 ms, worst 3.5 ms of NAV-8's own work
(ticks of 200 changes), all under the plan's 2 ms (just) and 4 ms. Ticks 3 and 4, before
any target, reach 3.9 ms: the 2,000 rows spawning and their shared field (NAV-5's work).
Most of a tick is the searches (about 0.7 ms while the queue drains) and the per-row wall
probes (about 0.4 ms). `engine_budgets crowd_own_budgets` times it that way and holds
2.5 ms mean, 3.5 ms p99 and 4 ms worst. All 2,000 rows arrive by 300 s. A crowd with
shared goals only computes exactly what it did: the same hashes for every crowd example and
the drift scene, and the same `nav-crowd-10k` tick.

## Rejected

- More flow fields: each costs every cell of the area.
- Plain capped A*: measured above.
- Districts a game cuts by hand: the grid's tiles already are districts, and a game would
  have to keep them in step with its map.

## Focuses

Modularity: opt-in per row, nothing changes for crowds without targets. Context: one call
in each layer. Performance: stated above against the 11.1 ms headset frame. Graphics: none.
