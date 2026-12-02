# 0343: Scripts and inactive entities

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context).
Roadmap package CORE-2.

## Context

Scripts need to switch entities (Unity `SetActive`), read whether one is on
(`activeInHierarchy`) and react to being switched (`OnEnable`, `OnDisable`). An off entity's
timers must keep the time they had left.

## Options for timers

1. Keep absolute due ticks and let every due timer fire at once when the entity comes back.
   Wrong for cooldowns.
2. Keep a separate component with the tick the entity went off. One more registered type for
   one number.
3. Write the tick into the timers' own JSON text (`off`) and move every due tick later by the
   ticks spent off when the entity comes on. `ScriptTimers` is already saved and hashed.

## Decision

- `entity.setActive(on)` adds or removes `Inactive` at once; the engine's update after the
  script stage switches the entity, so `entity.active` (true when not off) changes then.
  `engine.find` and `engine.query` still return off entities, so a script can switch them on.
- Hooks `onEnable(self)` and `onDisable(self)` run for the switches the core recorded
  (0342), in that order, before the turns (switches made between ticks, by an operation or
  at the tick's start) and right after the core's update that follows the script stage. They
  run only for entities whose `start` has run: an entity that comes on for the first time
  gets `start` on its next turn instead, and `ScriptState` keeps meaning "started".
- Timers: option 3. Going off writes `off` after `onDisable` (so timers it sets wait too);
  coming on shifts the timers before `onEnable`. An off entity gets no turn, so messages wait
  in its inbox and contacts do not happen (it has no body).
- `engine.destroy` of an off entity still removes it and calls `onDestroy`.

## Consequences

- The hook code is in `crates/marionette-script/src/switch.rs` and `__switch` in the prelude;
  turns gained one filter. Scenes without `Inactive` take one resource lookup per call point.
- A hand-written scene that starts an entity off with pending timers in `ScriptTimers` and no
  `off` mark fires them when it comes on; saves made by the engine always carry the mark.
- Proof: `crates/marionette-script/tests/inactive.rs` (turns, hooks, timers 10 and 20 moved to
  30 and 40, a snapshot taken while off continues the same) and
  `crates/marionette-cli/tests/inactive.rs` (an operation edit reaches the hooks).
