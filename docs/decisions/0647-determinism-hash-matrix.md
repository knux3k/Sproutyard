# 0647: The hash set on every axis

Date: 2026-12-06. Status: accepted. Package TLS-12. Focuses 3 (performance), 2 (limited
context).

## Context

Pinned hashes held x86-64 Linux, x86-64 Windows and ARM64 Linux equal on short runs only. No
test held long runs, debug against release against the distribution profile, one job thread
against many, or CPUs with and without fused multiply-add.

## Decision

- A hash set, `determinism/hashset.json` (format `marionette.hashset`): the drift scene, the
  eight proof games with their recordings, physics 2D and 3D, kinematic platforms, navigation
  (flat, crowd, 2D, round worlds), animation, scripts, spawning, time control, tile maps and the
  job example, each for 10,000 ticks.
- `state_hashset` runs it and writes a hash trace (`marionette.hashtrace`): per run the full
  final hash and the first 16 hex characters of the state hash every `every` ticks, and the
  build it came from, read from the build itself (OS, CPU, debug assertions, fused
  multiply-add, job threads). 16 characters keep a 10,000-tick trace at 160 KB with a false
  match near one in 10^19 per probe.
- Comparison is `state_bisect` against a recorded run: `b` may be `{trace, name}`. It probes
  only recorded ticks, comparing this build's state with the recorded hash, so one build
  explains a mismatch with another machine without running it. `state_hashset` with `against`
  does this for every run whose final hash differs.
- Hashing a large scene costs about a tick in a debug build, so the nightly run records every
  10 ticks and a mismatch names a window of 10. `explain: {run, tick}` records that run at
  every tick and keeps its states in the window, after which the comparison names the exact
  tick and the differing entity, component and field (module state is not carried across
  machines).
- `.github/workflows/determinism.yml`, nightly and on demand, outside the pull request gate
  (decision 0260): five axes (Linux x86-64 debug with one job thread, the distribution profile,
  release built for x86-64-v3 with fused multiply-add and 16 threads, Windows x86-64 release,
  Linux ARM64 release with 3 threads), then a compare job in the plain x86-64 release build
  that reads every trace. It also runs on a pull request that changes the workflow or the set.
- The promise table is in ARCHITECTURE.md ("Determinism").

## Consequences

A difference between builds or machines turns the night red with the run, the axis and the
window, and one dispatched run names the fields. Adding a run to the set is one line.

## Update 2026-12-14

The debug axis outgrew its 45-minute job limit (about 10 minutes of build and 35 or more of
hashing; cut off on 2026-12-14, 42 minutes the day before). Its limit is now 75 minutes for
every axis job. Fewer ticks or a coarser `EVERY` would have shortened it by weakening the
check, so the limit moved instead.
