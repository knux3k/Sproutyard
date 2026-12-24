# 0810: Few fine fluid tiles step on the calling thread

Date: 2026-12-24. Status: accepted. On decisions 0477, 0481. Focus 3 (performance).

## Problem

Fine fluid tiles (PHY-9) were handed to the job pool whenever more than one tile stepped in
a tick. With only a few small tiles awake (water poured near two hands at 0.25 m cells),
waking the pool cost more than the work: a game measured 1.48 to 1.61 ms a tick on four
threads against 0.9 to 1.1 ms on one, with the same result.

## Decision

The tiles stepping in a tick go to the pool only when they hold at least
`engine_fluid::fine::PARALLEL_MIN_CELLS` = 4,096 fine cells (16 tiles of 16 x 16 cells, or 4
of 32 x 32); below that they step in order on the calling thread. Each tile steps only its
own grid either way, so the bytes are the same on any thread count on both sides of the
line (test `few_tiles_step_on_one_thread_and_many_on_the_pool_with_the_same_bytes`).

Measured on a 4-core cloud container, release, 64 x 64 coarse cells of 2 m with 16-cell tiles
of 0.25 m and a pond spilling at each focus (ms a tick, one thread / four threads before /
four threads after):

| awake tiles | 1 thread | 4 before | 4 after |
|---|---|---|---|
| 3 of 256 cells | 0.53 | 0.75 to 0.90 | 0.51 |
| 6 of 256 | 0.71 to 0.84 | 0.89 to 1.10 | 0.71 |
| 12 of 256 | 1.06 to 1.20 | 1.17 to 1.41 | 1.05 |
| 36 of 256 | 2.6 to 3.1 | 2.0 to 2.4 | 1.9 |
| 10 of 1,024 | 2.8 to 3.0 | 2.0 to 2.3 | 1.7 |

2,048 left 12 small tiles slower on the pool; 8,192 gave up part of the gain at 5 to 10 large
tiles. The engine budget `fluid_fine_budgets` (16 tiles of 1,024 cells, on the pool both
times) reads 2.73 to 2.86 ms against main's 2.78 to 2.95 ms (budget 3).

The coarse grid already steps on one thread below `engine_jobs::PARALLEL_MIN_LEN` cells and
is unchanged.
