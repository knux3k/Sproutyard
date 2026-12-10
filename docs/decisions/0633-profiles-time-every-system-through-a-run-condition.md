# 0633: Profiles time every system through a run condition

Date: 2026-12-09. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

`observe_stats` gave average, worst and last step time, `perf_suite` percentiles per case and
`observe_stats` with `scripts` the time per script file. Nothing said which system made one
tick slow. TLS-3 asks for time per stage and per system in a bounded ring, off unless a session
asks, one branch when off, and allows per stage plus per-module counters if per-system times
cannot be had cleanly.

## Options

1. bevy's `trace` feature: a `tracing` span per system. Spans and their name strings are made
   on every run even with nothing listening, so the cost while off is not one branch, and the
   allocation budget of the proof games would move.
2. A custom executor that times each system. bevy keeps the executor's view of a schedule
   private outside its crate; reaching it needs `unsafe` (`SystemSchedule::systems_mut`) and
   copies of private code.
3. Marker systems between stages or around every system. Stage markers give stages only;
   markers around every system need extra ordering edges, which can change the order systems
   run in and so the state hashes.
4. One more run condition on every system. A single-threaded schedule evaluates a system's
   conditions right before running it, so the time between two conditions is the system that
   ran between them. Conditions are added to the schedule graph after the modules add their
   systems (`ScheduleGraph::systems.get_conditions_mut`), before the schedule is built.

## Decision

Option 4, in `crates/engine-core/src/profile.rs` and `Sim` (`profile_start`, `profile_stop`,
`profile`).

- Each condition returns `true`; while profiling is off it reads one atomic flag and nothing
  else, and the `Sim` tests one `Option` per tick. While on, it stores the time in its
  system's slot of an array of atomics shared through an `Arc` (conditions must be read-only
  systems, so they cannot hold `ResMut`); after the tick the profiler takes differences in
  run order. Nothing is written to the world. Measured in release against 200 empty systems
  (`profile::cost`): about 10 ns per system off (bevy evaluating any condition) and 37 ns on.
- Systems are named `module:stage#n`: the module that added them (`core` for built-ins), their
  stage, and their place among that module's systems of that stage in run order. bevy's own
  names need its `debug` feature, which brings in a crate the workspace does not have, so
  this escalation point is avoided; when bevy keeps names they follow the short name. Systems
  bevy inserts itself (`apply_deferred`) count for the system before them. The `Sim`'s own
  work after the schedule (scene change, compose, world cells) is `sim::after_schedule`.
- The ring keeps 600 ticks by default (at most 3,600), each with its total, allocations and
  nanoseconds per system; every row is made when the names are read, so recording allocates
  nothing per tick. A schedule built again with other systems starts the ring over.
- Ticks over twice their budget (the tick length unless asked) are kept as hitches, at most 32,
  with their stages and three slowest systems. A window adds frames (budget one 60 Hz frame).

## Consequences

A planted slow system is named first (`engine_core::profile::tests`), state hashes are the
same with profiling on (`profiling_changes_no_state`; drift hash unchanged). Time before the
first condition of a tick (bevy building a schedule on its first run) is in the tick total
but in no system. `Instant::now` in `profile.rs` is listed in `determinism/source-check.json`.
