# 0567: Cheap snapshots: restore from copied values, not from scene text

Status: accepted

## Problem

A rollback game keeps a snapshot of every tick and restores one several times a second.
`Sim::save_state` and `Sim::restore` go through scene text (decision 0076): on a 1,000-entity
scene with physics and a script that is 29 ms to save and 36 ms to restore in a release build,
far over a 16.7 ms frame. Text also makes values canonical again on the way back, so a peer
that restored would hold slightly different values from one that did not: a rollback could
itself cause a desync.

## Decision

- `Sim::checkpoint()` returns a `Checkpoint`: copies of every registered resource and scene
  component with each type's own `Clone` (the copy `capture_state` makes for saves), plus tick,
  RNG state and each module's `Module::checkpoint` bytes.
- `Sim::rewind(&Checkpoint)` builds the world from those copies: the same `world_from` path as
  a restore (registry, hierarchy, off states, prefab sets, every module's `init`, a new
  schedule), but the scene part is `scene::Capture::insert_into`, which inserts second copies
  (`TypeEntry::dup`, a typed `Clone` per registered type) in the order a load from text uses:
  resources by name, entities by id, components by name with the game's store last. The
  checkpoint is kept, so a rollback can return to the same tick twice. The event log is
  moved, not copied, and rewound to the tick (decision 0367).
- Two new `Module` methods with defaults: `checkpoint` (default `save`) and
  `rewind(old, new, bytes)` (default `load`), where `old` is the world being left. A
  checkpoint is only ever rewound into the run it came from, so state that only grows can be
  cut back instead of copied. The input module uses this for its recording of every action
  change: the checkpoint keeps its length, the rewind takes the old world's recording and
  truncates it. Copying it every tick made a ten-minute two-player run take 467 s instead of
  34 s (debug, cloud container), and the cost grew every minute of a match.
- `Checkpoint::state_hash` gives the hash the sim had at the checkpoint, so confirmed ticks are
  hashed from their checkpoint after the sim has moved on. `scene::Capture::to_scene` gives
  the scene without consuming the capture.
- Saves keep `save_state`, `capture_state` and full module bytes: a save must stand alone.
- Budgets (`engine_budgets::rollback_budgets`, release, scaled by 2 on CI): one checkpoint of
  a 1,000-entity scene (999 physics cubes and a script) 1.0 ms (measured 0.39 ms in a cloud
  container), one rewind 8 ms (measured 4.1 ms; the scene-text path measured 25 ms and 31 ms
  there).
- A rewind starts every script file again (the script module's `init`), so state kept in a
  script's top-level `let` or `var` (`script.module_state`, SCR-2) is lost. `RollbackSim`
  collects those warnings from the event log and `net_simulate` reports them in
  `rollback.warnings`; the skill says to keep such state on entities (`self.state`).
- Stability mode `rollback-duel` (kind `sim`, new mode field `rollback: {every, depth}`)
  rewinds 8 ticks every 4 ticks for the long run and feeds input tick by tick, so the replay
  check compares a run full of rewinds with one that never rewound, and the memory check sees
  tens of thousands of rewinds. Its tick budget, 12 ms, covers a rollback tick (rewind plus 9
  ticks; 5.9 ms measured at p99 in a cloud container).

## Consequences

- A rewind still builds a new world and schedule and starts every module again (physics
  bodies, the script engine). Rewinding in place, keeping module state, would be faster and is
  the next step if a game needs it.
- A module whose state is neither in components nor in its saved bytes would be lost by
  either restore; the snapshot check of every stability mode guards that already.
