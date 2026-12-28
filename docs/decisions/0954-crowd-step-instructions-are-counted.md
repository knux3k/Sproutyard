# 0954: Round crowds find their cells faster, and a crowd step's instructions are counted

Date: 2026-12-28. Status: accepted.

## Problem

`crowd_round_budgets` held the time of 10,000 rows on a round world to 1.7 times the time of the
same crowd on flat ground (decision 0608). On main it failed at 172 % with 1.83 ms, the fastest
time it ever had: the same code had passed at 149.5 % an hour before on a slower runner. On one
machine, unchanged code gave 127 % to 142 %. A share of two times says little about the code.

Behind the noise the share had also grown, from about 137 % to 147 %, since decision 0826 took a
slow rounding call out of the flat grid's cell lookup. The round grid's lookup kept its own cost:
two halving searches over the cell edges for every point, several points a row and tick, an
eighth of a round crowd's step.

## Decision

- `Grid::axis` starts from a hint: -1 to 1 is cut into two slices a cell, each naming the cell
  edges under it, and the search walks from there, in either direction, until it stands where
  the halving search ends. The hint only says where to start, so rounding cannot change a cell.
  Four bytes a cell of a face's edge.
- `Grid::cell_of` has the six faces written out in place of dot products with axis vectors.
- `scripts/crowd-step-cost.sh` counts the instructions of 120 ticks of 2,000 rows, on flat ground
  and across a corner of a round world, under valgrind on one thread, and fails 2 % above
  today's counts, as `fluid-step-cost.sh` does (decision 0963). The budgets job runs it on main
  and in full runs. Only the ticks count, not the loading.
- `crowd_round_budgets` keeps the round crowd's own time limit and prints the share.

Rejected: a larger share, which would hide the next real loss and still depend on the runner.

## Result

| | before | after |
|---|---|---|
| Round, million instructions | 1,401 | 1,274 |
| Flat, million instructions | 1,117 | 1,117 |
| Round to flat, in instructions | 125 % | 114 % |
| Round, five runs of `crowd_round_budgets`, mean (each) | 2.71 ms (2.32 to 2.95) | 2.47 ms (2.22 to 2.70) |
| Flat, the same runs | 2.04 ms (1.66 to 2.19) | 1.97 ms (1.73 to 2.21) |

The runs took turns, old and new. State hashes do not change.
Tests: `cargo test -p engine-nav --lib grid` compares both lookups with the old ones on every
cell edge and a float to each side, on faces' edges and corners, and for numbers out of range.
