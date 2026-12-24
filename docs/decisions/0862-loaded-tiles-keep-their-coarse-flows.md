# 0862: Loaded fine tiles keep the coarse flows saved under them

Date: 2026-12-24. Status: accepted. On decision 0481. Focus 3 (performance: netplay and
saves compare state hashes).

## Problem

With fine fluid tiles open, the state hash right after a load (`Sim::restore`, a late
joiner's snapshot, scene text) differed from the hash the state was saved with, and matched
again from the next tick. The coarse step's second half moves momentum with the water, so a
coarse cell under a tile that takes water from outside leaves an outflow on the face to the
next owned cell. The next first half sets every face between two owned cells to zero, so the
number never acts. Loading marked the tiles' cells owned through the same call that opens a
tile, which also cleared those faces, so the loaded coarse cells were not the saved ones.

## Decision

`Fine::own` takes `stop`: a tile that opens or closes stops the flows between owned cells as
before, and a loaded tile passes false and keeps the cells as they were saved. Running
results do not change (the first half of the next step still sets the faces to zero), and the
hash after a load is the saved one. Test
`a_restored_save_with_open_tiles_has_the_hash_it_was_saved_with` checks the hash right after
`restore`, one tick on, and right after a rollback to a checkpoint. Netplay's late join sends
`Sim::save_state` bytes, the same path.
