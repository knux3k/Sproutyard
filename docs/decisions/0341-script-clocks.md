# 0341: Script clocks under time control

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (tokens). Roadmap package
CORE-1, with 0340.

## Context

Script timers (`engine.after`, `engine.every`), `engine.tick` and `DestroyAt` counted the
tick counter. With a pause (0340) a game's timers must stand still while a menu's keep
running.

## Options

1. Two timer kinds (`after` and `afterReal`). Doubles the API and every script must choose.
2. One clock per entity: game time, or the tick counter on a `WhilePaused` entity.

## Decision

Option 2.

- `engine.tick` reads `time::script_tick` for the entity whose turn it is: the tick counter
  on a `WhilePaused` entity, game time on any other (and outside a turn). Timers store and
  compare that clock, so a game timer keeps the time it had left across a pause and a menu
  timer counts every tick. Without `TimeControl` both clocks are the tick counter.
- `DestroyAt` counts game time for every entity: `engine.destroy(e, seconds)` adds to game
  time, and the removal check compares with it. A destroy with no delay, made by a menu
  while paused, still removes the entity in that tick.
- While paused only `WhilePaused` entities get a turn. Messages to others wait in their inbox.
- Contacts reach scripts one game tick late, from the last tick that ran
  (`TickPause.last_run`), so a hit just before a pause is delivered on the first tick after
  it. It is a runtime record like the event log contacts are read from: after a restore the
  previous tick is used, as before.
- An entity that gains or loses `WhilePaused` while it has timers keeps their tick numbers,
  now read on the other clock: gaining it makes them due up to `paused_ticks` earlier,
  losing it later. Put the marker in the scene file, or cancel and set timers again after
  changing it.

## Consequences

- Scenes without `TimeControl` see the same numbers as before; pinned script hashes hold.
- Cost: one entity lookup per `engine.tick` call (a map the bridge already holds).
