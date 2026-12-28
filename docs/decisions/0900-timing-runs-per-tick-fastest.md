# 0900: Timing runs judge each tick's fastest time

Date: 2026-12-25. Status: accepted. On decisions 0031 (stability suites) and 0023 (frame
budgets on a hardware GPU only). Focus 3 (performance: a budget that means what it says).

## Problem

A mode's tick budget is judged on the p99 of one measured run. On a shared or noisy machine,
other load now and then adds time to a few ticks and the p99 goes over the budget although
the game is not slower. Raising the budget or the scale would hide real slowness too.

## Choice

A mode may set `timing_runs` (1 to 9, default 1). With N above 1, and only when time budgets
are checked, the measured run is played N times, each from a fresh load (and, for `render`
modes, a fresh offscreen renderer) with the same seed and input. For every tick index the
lowest time over the N runs is taken; `tick_budget_ms` is judged on the p99 of those lowest
times after warm-up, and `frame_budget_ms` the same way on whole frames. The budgets do not
change. A run is deterministic, so slowness of its own shows on the same tick in every run,
while load from elsewhere only adds time.

- The runs must do the same work: when their final state hashes differ the mode fails with
  `timing_runs_differ`, naming the run and both hashes.
- The per-tick minimum hides a stall that does not repeat on the same tick (disk, thread).
  The result lists each run's own p50, p99 and max (`timing_runs`) so such a stall stays
  visible; they are not judged.
- 0 or more than 9 is refused when the suite is read (`stability.suite`).
- Without time checks (debug builds by default) only one run is played: the others would
  measure nothing. Memory is judged on the first run, as before.
- The cost estimate for shards and time limits counts every timing run.
- With 1 (or no field) the result is the same as before, field for field.

## Rejected

- The median or mean of the runs per tick: other load still moves them; the minimum is the
  time the work takes.
- The best run's p99: one run's stall on another tick would still count.

## Tests

`crates/engine-agent/src/stability.rs` unit tests (per-tick fastest and p99 on fixed times,
one run as before, differing hashes, cost); `crates/engine-cli/tests/stability.rs`
`timing_runs_play_the_measured_run_again_and_one_run_is_as_before` and
`timing_runs_out_of_range_are_refused`.
