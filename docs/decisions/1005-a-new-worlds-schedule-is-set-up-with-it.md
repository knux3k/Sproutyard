# 1005: A new world's schedule is set up where the world is built

Date: 2027-01-01. Status: accepted. Builds on 0909 (worlds built off the ticking thread).

## Problem

A new world gets a new schedule, because systems keep state per world. The commit made it on
the thread that ticks, and the schedule set itself up at its first run: every system's
parameters and queries, then the run order of all of them. So the first tick of a scene or a
loaded save took several times what the next ones took, outside every system, at the moment the
loading card goes.

## Decision

- The build makes the schedule and calls its `initialize` on the new world, after the last init
  (and, for a restore, after each module's `load`). The commit only moves it in. In C terms: the
  worker hands over a struct that owns the world and its filled-in function table, where it
  handed over the world alone.
- A change or restore made in place goes through the same code on the calling thread, so both
  ways lay a world out alike. The first world of a run, `reload` and `rewind` are as before.
- `Module::add_systems` and the making of systems' `Local`s run on the build thread, like `init`:
  nothing in them may be bound to a thread. They also run before `carry_over`, so a `Local` that
  reads the world while it is made does not see what is carried. No engine system does.
- No system runs at the setup. Setting a system up puts its last run as far back as change
  detection reaches, so its first run, in the first tick, still sees everything as changed, with
  what `carry_over` put in after the setup. Nothing adds a system later, so the setup is not
  done again.
- A schedule that cannot be set up is left to the first tick, which fails with the same message
  as before.

## Measured

Release, a 4-core cloud machine, median of 7, 75 systems, ms
(`cost_of_a_new_worlds_first_ticks` in `engine-cli` `tests/scene_build.rs`):

| Scene | Put in place | First tick |
|---|---|---|
| level2 (scripts) | 0.93 to 0.55 | 1.91 to 0.42 |
| round-world | 1.31 to 0.88 | 1.96 to 0.26 |
| fluid-terrain | 0.93 to 0.60 | 2.08 to 0.70 |
| fluid-valley | 0.94 to 0.57 | 2.03 to 0.75 |
| weather-water | 0.88 to 0.63 | 2.38 to 1.07 |

Of about 2.2 ms moved, making the schedule is 0.4, the systems' parameters 0.15 and the run order
1.7. A game with more systems has more to gain. The second tick and later ones are unchanged.

## Checks

`engine-core` `tests/scene_build.rs`: `a_new_worlds_systems_are_set_up_on_the_build_thread`,
`a_first_run_sees_everything_as_changed` (ordinary and exclusive systems, a scene change and a
restore, ahead and in place), and the same hashes, events and recordings built on either thread
(there and in `engine-cli`).
No `unsafe`.
