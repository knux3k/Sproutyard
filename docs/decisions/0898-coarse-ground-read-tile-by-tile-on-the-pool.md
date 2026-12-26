# 0898: Coarse ground under a wide field is read tile by tile, on the pool, heights only

Date: 2026-12-26. Status: accepted. On decision 0652 (WLD-19, coarse ground) and 0869.
Focus 3 (performance).

## Problem

A coarse fluid field over tiled ground that is not loaded reads its ground from each tile's
coarse samples (16 x 16 heights), made from the tile's file on first use and kept. A field
of 4 m cells over 1,024 tiles of 64 m loaded in about 55 ms on 4 cores
(`a_wide_field_over_1024_tiles_loads_quickly`, ignored): every tile's file was read and
decoded whole (heights, layer weights and copies of both) one after another, and every one
of the field's 262,144 points took the shared cache's lock to find its tile's samples.

## Decision

- A ground read first makes, on the job pool, the samples of every tile it covers that is
  neither loaded nor kept, and keeps them in tile order (flat tile sets; round sets as
  before).
- Points of one read reuse the last tile's samples without the lock (`LastCoarse`).
- A tile with a file and no edits gives its samples from the heights at the sample points
  alone, read straight from the file's bytes after its header is checked.

The samples are a pure function of the component, its files and its edits, so the answers
are the same: every terrain, coarse ground and far view test passes, and
`a_field_over_many_tiles_reads_the_same_ground_on_any_thread_count` pins the bytes of water
settling over 64 tiles from before the change, on 1 and 4 threads.

## Costs and limits

The same 1,024 tiles: about 20 ms (scene made); the rest is building the field itself and
the per-point blend. A small file of coarse heights beside the tiles would save the file
reads too, but could go stale when a tile is rebuilt, and machines would then disagree; it
was not built.
