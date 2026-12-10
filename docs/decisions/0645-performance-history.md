# 0645: Performance history on main

Date: 2026-12-10. Status: accepted. Package TLS-11. Focuses 3 (performance), 2 (limited
context: the answer is at most 8 + 8 lines).

## Context

CI holds fixed budgets and `perf_compare` compares two reports by hand. A slow 2 % a week
passes every budget until it does not. Shared runners are noisy: ten equal full suite runs
in a 4-core cloud container (no GPU cases, release) moved a time by up to 80 % of its
median between runs (tick p50 of `sim/job-swarm`), and the three-sigma noise of the time
series had a median of 18 % and a 90th percentile of 37 %. Counts did not move: allocations,
draw calls, instances and triangles were equal in all ten runs. The heap after loading moved
up to 1.9 % (hash seeds, allocator).

## Decision

1. **A history file, outside main's tree.** Each push to main runs `scripts/perf-history.sh`
   in the `perf` job: the suite (sim and startup cases, `no_gpu`: the render cases take over
   ten minutes on a software GPU and say nothing about a real one) then `perf_history`. The
   file is `history.json` on the orphan branch `perf-history`, one commit replaced each
   time. A pull request never writes it.
2. **A bounded file.** Per machine class (OS, architecture, profile, cores, GPU kind, CPU
   model) the newest 200 points, nine numbers per case. A different class is a different
   series and is never compared (a new runner CPU starts a new series).
3. **What counts as moved.** Counts (allocations per tick, draw calls, instances,
   triangles) move at 1 %, one point after the step is enough; the heap after loading at 5 %.
   A time needs 10 % and 4.5 sigma of its own noise (the noise left once the step is taken
   out) and three points after the step, so one slow run is not a step. At least 8 points
   come before a step; with fewer than 12 points the answer says there is nothing to
   compare yet. The step is the split into two flat pieces with the least distance to each
   piece's median. Slow drift over the stored span (newest 10 against oldest 10, from 30
   points) is named when no step explains it.
4. **The commit range** is the last good point and the first bad one (`git log a..b`). One run
   on main can cover several merges, so the range can hold more than one.
5. **One operation**, `perf_history` (group `perf`): without `report` it only reads. The job
   summary prints its answer as two tables.

## Four focuses

Performance: this is the tool for a slow drift. Context: the answer is bounded (8 steps and
8 drifts, the rest as a count). Modularity: reads the `perf_suite` report only. Graphics: the
render cases stay out of the history until a runner with a GPU exists.

## Not done

The planted 20 % slowdown on a CI runner (the test uses points built from real reports and
a unit test; see PERFORMANCE.md). The noise floor of GitHub's runners (measured in the first
nights).
