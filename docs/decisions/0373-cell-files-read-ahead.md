# 0373: Cell files are read ahead in the background, and the asking tick takes the result

Date: 2026-12-16. Status: accepted (package WLD-11, its part "loading off the frame").
Focuses 3 (performance), 1 (modularity).

## Context

World cells (decision 0377) read and parsed a cell's file inside the tick that asked for it.
On a slow disk or with a large cell, that tick, and its frame, paid for the whole read. AST-8
(decision 0552) moved scene changes off the frame by holding the tick until the host has
read the file; `Jobs::later` (decision 0716) gives background work that ends while frames go
on. What a cell brings, the ids it sets aside and what it counts are hashed state, so they
must still be fixed at the asking tick, whatever the disk does.

## Options

1. Hold the tick like a scene change until the host has read the file: the frame no longer
   blocks, but the simulation stops for as long as the read takes, every time a cell is
   asked for.
2. Ask in one tick and fix the cell's contents in a later tick once read: changes what
   `WorldCellState` holds and when, so every pinned world-cells hash would move.
3. Read ahead: cells about to be asked for are read and parsed in the background before the
   tick that asks; that tick takes the result (or waits for what is left of it). State and
   ticks stay exactly as they are.

## Decision

Option 3.

- After each hook run, the cells within `radius + cell_m` of an anchor (one cell beyond the
  loading reach) that are not live, not arriving and have a file to read start a read on
  the background threads of `Jobs::later`: the `CellReader` reads the file, `scene::parse`
  parses it, nearest an anchor first, at most 32 started a tick and 1,024 held.
- The asking tick takes the read for its cell: waits for it if it is still running, reads
  again in the tick if the file's size or modification time changed since (stamped before
  the read). Ids, typed components and spawning stay on the main thread as before. Reads
  for cells that leave the ring are dropped.
- Only while `background_work()` is on (the windowed and headset runs). Headless runs,
  tests and agents read in the asking tick as before and never read a cell that is not
  asked for.
- `CellStats` counts `read_in_tick`, `ahead_started`, `ahead_held`, `read_ahead`,
  `ahead_waits` and `ahead_stale` for `world_cells_info`.

## Consequences

The same hashes with and without reading ahead, also when a file is rewritten after its
read (`engine-cells/tests/ahead.rs`). With a 15 ms read per file and steps 5 ms apart, 24 of
36 cell reads left the tick (the rest are the starting cells and the rewritten one), no tick
waited, and the longest step without a read of its own was 3.4 ms against 21 ms reading in
the tick (debug build, 4-core Linux cloud machine). Not moved: turning parsed values into
typed components and spawning them (bounded by `per_tick`), the very first cells of a
world, which load before its first tick, and terrain tile files (WLD-9), which keep their
own loading.
