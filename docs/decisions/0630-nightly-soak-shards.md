# 0630: A nightly soak in shards that always leaves a report

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

The nightly long soak ran every mode (44) at long length, 3 seeds, on two systems in one job
with a 120-minute limit. All 19 scheduled runs were cancelled at the limit, and
`report.json` was written once at the end, so a cancelled run kept nothing. Nobody was told.

## Options

1. Raise the limit. Jobs are capped at six hours and the work is longer than that.
2. Cut the suite into shards that run side by side, stop starting new runs near a time limit,
   write the report after every run, and join the shards in one job that alarms.
3. Shorten the long length. That weakens what the soak is for.

## Decision

Option 2.

- `stability_run` and `marionette stability` take `shard` (`k/n`: modes in suite order,
  every n-th from the k-th), `time_limit_s` (`--time-limit-min`), `rotate` and
  `progress_file`. No run starts after the limit, and a later seed of a mode starts only if
  the earlier seed's time says it would fit. What did not start is `skipped` (with its
  reproduce command) and the report says `complete: false`.
- The report file is rewritten crash-safely (`write_replacing`) after every run with
  `finished: false`, and the last write says `finished: true`. A cancelled job's upload
  therefore holds every finished run, and `finished: false` tells the joiner it was cut.
- Rotation: the shard's list starts `rotate` modes further on, the nightly job passes its run
  number. A mode that does not fit in one night is first on a later one: with m modes in a
  shard, every mode runs long at least once in m nights.
- The workflow runs 6 shards on each of two systems, each with a 50-minute start limit and a
  75-minute job limit. The join job always runs: `marionette stability-join` makes the table
  for the job summary and is red for a failed run, a report with `finished: false`, an
  unreadable report, or a missing one (12 expected). Rotated-out runs are listed, not red.
- A red night opens one issue labelled `nightly` or updates the open one (and comments).
  The text holds mode names, seeds, runner labels and the reproduce commands, no machine names.
- A dispatch with `plant_fault` plants a panic in shard 1, which must turn the run red and
  prints the issue text without making an issue.

## Consequences

Cost per night is about the same compute as before, but it now ends and reports. Hash and
scenes are untouched. An incomplete night is shown in the summary as rotated out; if it ever
shows the same mode skipped on many nights, the shard count should go up. Failed runs'
input files are written only when a run ends normally (the progress report holds the
reproduce command).

## Update 2026-12-03: first scheduled night

7 of 12 shards ended in 60 to 70 minutes; 5 hit the 75-minute job limit (one run can be longer
than the time left, so a start limit alone is not enough). The alarm worked (issue opened with the
unfinished shards). Changes: shards are dealt out by estimated cost (ticks times a weight per
kind) instead of by position; the nightly runs 1 seed per mode (the seed is the run number, so
coverage still moves); each run prints one timing line to the job log and the summary lists the
slowest 12 runs, so the weights can be corrected from real numbers (no artifact download needed).

## Update 2026-12-04: first hand-started run on the balanced split

All 76 runs that ran passed. But 8 of 12 shards were cancelled at the 75-minute job limit: render
runs (54,000 frames on a software GPU) take 700 to 2,500 seconds each, and a start limit lets a
40-minute run begin at minute 49. Change: the limit now applies to the expected end of a run
(earlier seed of the same mode, or the shard's measured seconds per cost unit, plus 25%), set to
minute 65 under a 75-minute job. The first run of a shard always starts. Total work is still more
than one night's six shards hold, so some render modes are rotated out each night (listed, not
red); the rotation brings them first on other nights. If the slowest-runs table shows that is too
slow, the options are more shards (the 20-runner account limit caps this at 10 per system) or a
shorter long length for render modes, which is the owner's call.

## Update 2026-12-04 (later): second balanced run

Linux: all 6 shards finished (82 runs passed, 15 rotated out). Windows: 5 of 6 shards were cut at
75 minutes. Measured: one render run is 70 to 4,100 seconds, and the same mode is 3 to 10 times
slower on the Windows software GPU than on Linux, while sim modes are the same on both. One
estimate per shard cannot be right for that. Changes: the estimate uses the measured rate of the
same kind of mode on the same machine; a hard stop cuts any run still going 5 minutes after the
start limit, reported as not run (`skipped` with a `note`), never as a failure, so a shard always
finishes and uploads. The per-mode times are in the job logs of runs 47330376395 and 47358643003.

## Update 2026-12-04 (evening): the limit did not count the build

With the hard stop in place, 7 of 12 shards were still cancelled at the 75-minute job limit. The
limits count from the start of the soak, but the job limit also holds checkout, toolchain and the
release build (several minutes, longer on Windows). Change: the soak's own limit is 55 minutes
(hard stop at 60) and the job limit 85, so the build has 25 minutes of room.

## Update 2026-12-05: shorter render runs (owner's choice)

With the limits right, about half of the 138 runs of a night were rotated out, because render
runs on the shared runners' software GPUs take 12 to 70 minutes each. The owner chose shorter
graphics runs: `long_ticks` of the 36 render modes goes from 54,000 to 18,000 frames (5 minutes of
game time instead of 15; the fast length is unchanged). About a third of the render work, so most
modes should fit each night. The first nights after this show the new rotated-out count in the
summary; if it is still large, shards can go to 10 per system.
