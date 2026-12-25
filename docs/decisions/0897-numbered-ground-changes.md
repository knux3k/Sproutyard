# 0897: Ground changes are numbered, so a reader never misses one made later in the tick

Date: 2026-12-25. Status: accepted. On decisions 0333, 0430 (the ground seam), 0482
(fluid over terrain) and 0494 (navigation over changing ground). Focus 1 (modularity).

## Problem

The ground seam's `GroundAccess::changed` lists the rectangles changed since the end of the
last tick, and the terrain clears that list at the end of each tick. A reader that runs
before a change in the same tick never sees it: game code that digs in the effects stage,
after the fluid step (logic) and after navigation's read (effects), changed the ground for
good while the water kept the old bed and agents kept the old heights. A game hit this with
digs made by hand: the hole stayed dry.

## Decision

- `engine_core::ground::GroundLog`: the changes in the order they were made, each with a
  number. A reader holds the number of the next change it has not read and asks
  `GroundLog::since(number)`; it gets every change once, wherever in the tick it was made.
  A reader with no number yet starts where the last tick ended. `GroundChanges { since }` is
  the seam's function for it, a resource of its own beside `GroundAccess`, so ground modules
  written before it still build and readers fall back to `changed` without it.
- Bounded: changes from before the last tick, and any past 4,096 kept, fold into one
  rectangle that covers them all. A reader behind them reads that rectangle again: more work
  for a reader that skipped ticks, never a missed change.
- `changed` keeps its meaning (`GroundLog::this_tick`), so readers that use it are unchanged.
- The terrain keeps the log, pushes each edit and each tile it loads or unloads, and saves
  the log with its snapshot data while it keeps changes. The fluid module and navigation
  read numbered changes and save their number only while a change waits for them (eight
  bytes after the rest), so other snapshots keep their bytes and a snapshot taken between a
  late dig and the reader's next step continues as the run it copies.

Scatter still reads `changed`: placed things over a late dig are placed again only at the
next change there. It has no snapshot data of its own yet; moving it is a later step.

## Results

All 15 example tests over terrain (valley, tiles, recipes, round worlds and their water,
navigation pit and ramp, scatter, fluid surfaces) keep their state hashes, and the drift
hash is unchanged: in them every change came before its readers.

## Tests

`crates/engine-core/src/ground.rs` (`log_tests`: a change after a read is read once at the
next, folding, bytes round trip and damaged bytes refused);
`crates/engine-terrain/tests/late_dig.rs` (the water follows a change made in the effects
stage as it follows one made between ticks; a snapshot taken while it waits continues with
the same bytes; both fail without the change); `crates/engine-nav/tests/ground.rs`,
`a_pit_dug_after_the_read_reaches_an_area_that_reads_numbered_changes`.
