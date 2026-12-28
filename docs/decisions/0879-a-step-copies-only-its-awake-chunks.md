# 0879: A fluid step copies only the chunks of a strip it steps

Date: 2026-12-25. Status: accepted. On decisions 0481 (pieces) and 0863 (bands). Focus 3
(performance).

## Problem

A coarse step is split into pieces for the job pool: a 32-row strip across the whole width
of the field. Each piece's arrays are copied in (`Grid::gather`) and back (`scatter`) in both
passes, whatever part of it is awake. On a wide field with a few pools awake, the copies cost
more than the cells stepped: a 512 x 512 field of 4 m cells (256 chunks) with about 7 chunks
awake stepped in 2.6 ms (one layer) and 3.5 ms (two layers), when the cells' own work is
about a third of that.

## Decision

`Grid::pieces_in` cuts each piece it keeps down to the chunks from its first in the step's set
to its last. A cell's result never depended on its piece (round worlds already split strips),
so the bytes do not change: the state hashes of every fluid example, `ground-stores`,
`round-planets` and `weather-water` after 1,500 ticks are the same before and after, and the
new test `scattered_pools_on_a_wide_field_step_as_before_on_any_thread_count` pins the bytes
of a wide field with scattered pools from before the change, on 1 and 4 threads.

## Costs

The same field: 1.0 ms a step (one layer), 1.2 ms (two layers); release, 4 cores
(`a_few_awake_chunks_on_a_wide_field_cost`, ignored). Two awake chunks far apart in one strip
still copy what lies between them; cutting a strip into runs would save that too, but costs
more pieces and was not needed here.
