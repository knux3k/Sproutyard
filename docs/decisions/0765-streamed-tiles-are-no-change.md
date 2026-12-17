# 0765: Streamed tiles are no change to the ground's readers

Status: accepted

## Problem

Package TLS-17 asked what makes the heap grow once by about 128 MiB after warm-up with
streamed tiles. On the round-world scale scene with an anchor carried round a great circle
across four faces (`examples/round-world-scale/tour`), nothing grows. The heap follows the
loaded tile count, about 1.25 MiB a tile, so 31 to 36 tiles give 65 to 71 MiB. It stayed
flat over 8,000 ticks at 120 m/s and over 36,000 at 30 m/s (3.5 to 8.75 MiB growth against
the 32 MiB rule). The one cache, the coarse heights (WLD-19, at most 4,096 tiles, 8 MiB), is
filled by the first tick: the navigation surface reads the whole planet then (1,536 tiles,
3 MiB). The spike's one-time growth matches a loaded set that grew after warm-up (a wider
reach), not a cache.

The long tour found three faults instead:

- A restored world sent its tiles as changed ground: the first refresh of a world loads the
  tiles its component lists and reported each one as a change, so every reader read them
  again after a restore, which a run without one never does.
- A restored round navigation surface dropped every ground change until something read it
  whole: its cube map is worked out on first read, and `push_round` gave up without it.
  The restored run then parted from the run it copied (the fast tour failed the snapshot
  check).
- A round surface read a cell's ground at its centre point where a tile was loaded and as a
  coarse cell where none was. Every tile that streamed in or out changed cells, and every
  change restarted each crowd flow field over the whole planet: ticks of 7 to 12 ms (tick
  p99 11.9 ms against 8).

## Decision

- The first terrain refresh after a load or a restore reports no changed rectangles
  (`TerrainWorld::started`). Readers read whole after a load and kept what they read in a
  restore.
- `push_round` works the map out as reads do.
- A round `NavGround` surface reads each cell as one cell of its own size, loaded or not.
  Over tiles the ground answers that from the coarse samples, which are the live heights at
  the sample points, so the answer is the same whether a tile is loaded and edits still show.
  A read that finds the ground a cell already held marks nothing changed, so streaming starts
  no route check and no flow-field rebuild. Flat areas (NAV-6) are unchanged.
- `terrain_tiles_info` gives `coarse_tiles` and `coarse_max`, the stated bound.

## Consequences

- Stability mode `round-world-tour` (the tour at 30 m/s for 108,000 ticks) passes the 32 MiB
  rule. Its fast run's tick p99 is 4.6 ms, down from 11.9, and the restore check passes.
- A round cell stands on the coarse samples interpolated round its centre: at most
  0.4 m from the point height under a 12 m hill in the scale scene. That is within the half
  cell NAV-7 promises (8 m).
- Ground that a reader would see differently loaded and unloaded is still a change for flat
  areas over tiles; they read loaded tiles only.
