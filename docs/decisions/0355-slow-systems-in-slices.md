# 0355: Slow systems: work in slices over a period

Date: 2026-12-09. Status: accepted. Focuses 1 (modularity), 2 (tokens), 3 (performance).
Roadmap package CORE-10.

## Context

Weather, growth, an economy or a far crowd need not run every tick, and run all at once they
stall the tick that gets them. Each module would otherwise write its own "every N ticks, a part
at a time", with its own cursor to save and hash, and none of them would see the others.

## Options

1. Leave it to each module (today). Every module repeats the cursor, the save and the pause
   rule, and two of them can land their big tick together.
2. Slices by measured time ("run until 0.5 ms are used"). Different machines would do
   different work in the same tick: the state hash and lockstep break.
3. A scheduler in core that hands each registered slow system the next slice of its units
   every tick, the slice a pure function of the system's cursor and unit count.

## Decision

Option 3, in `crates/engine-core/src/slow.rs`.

- A module registers a `SlowSystem { name, period, units, run }` in its `init`
  (`SlowRegistry::add`): a stable name, a period in ticks of game time, `units: fn(&World) ->
  u64` and `run: fn(&mut World, from, to)`. Plain function pointers, like `DestroyHooks` and
  `GroundAccess`: no trait objects, no generics.
- A script registers one with `engine.everySliced(seconds, count, fn)` (the period in seconds,
  like `engine.every`; the count it gives again whenever it changes) and drops it with
  `engine.cancelSliced(fn)`. `fn(self, from, to)` is an exported function, called in the
  entity's turn after its timers and before `update`. Its cursor is named
  `script:<entity id>:<function>`; it waits while the entity is off and goes with the entity.
- After `k + 1` ticks of a pass a system has done `floor((k + 1) * count / period)` units; the
  last tick of the period takes the rest, so a pass over 100,000 units in 50 ticks does 2,000 a
  tick. `count` is read each tick (a module's `units`), so units added during a pass join it.
  A pass ends once its period has passed and its last unit is done; the next one starts on the
  following tick.
- Cursors live in the registered resource `SlowCursors { list }` (saved, hashed, sent to late
  joiners), in name order. `plan` runs after `Stage::Input` and before `Stage::Script` and
  writes nothing in a world that never had a slow system: the drift hash and every pinned hash
  hold. Module slices run in `Stage::Logic` after tweens, in name order.
- Slow systems see game time (decision 0340): a paused tick plans nothing and moves no cursor;
  speed changes only how many ticks a second run, so a pass takes the same game ticks at 0.5,
  1 and 8.
- `observe_stats` lists each slow system (`slow_systems`): period, count,
  units done in its pass, ticks waited, units and wall time of its last slice; at most 16 rows. Wall time is
  recorded for people and agents only; nothing in the simulation reads it.

## Consequences

- Cost: one exclusive system that returns at once without slow systems; with them, a sort
  check, one pass over the cursors and a sort of the due ones. Measured 14 us a tick for 64
  systems in a release build on a Linux cloud container (`slow::tests`).
- The core tool listing limit goes from 112,500 to 113,000 bytes for the `slow_systems` rows
  of `observe_stats` (seven fields; 112,824 with them, `--all-features`).
- A script turn that throws loses its slice, as a timer that throws is not called again.
- The budget and the order when it is short: decision 0356.
