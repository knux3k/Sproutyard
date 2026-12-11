# 0704: Day and night kit

Date: 2026-12-11. Status: accepted (KIT-17). Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics). The kits area had no spare number left, so this takes the
spare 0704 of the docs and releases area (nothing there uses it).

## Decision

- The clock is the `TimeOfDay` resource of REN-8 (decision 0393), not a second clock in a
  script. It is saved and hashed with the scene, and the engine already turns and colours the
  sun and feeds the sky from it. The kit adds what a game wants on top: named hours and a day
  count.
- `daynight.ts` (module: `init`, `onMessage`, `update`, `phaseAt`) and `clock.ts` (the whole
  script for the entity tagged `daynight`). Marks are `{hour, name}` in the entity's
  `ScriptInit` (default dawn 6, noon 12, dusk 18, night 21). Each tick the script reads
  `TimeOfDay.hours`, and for every mark the clock passed since the last tick emits
  `daynight.<name>`; a wrap over midnight emits `daynight.day` and counts the day. All state is
  in `self.state.daynight` (`marks`, `last`, `day`, `phase`), so a save, a replay and a hash see
  it.
- A move of half a day or more in one tick is a jump made by the game (`set_hour` message, or a
  resource write): it makes no events for the hours skipped and only resets `phase`. The
  message `set_hour {hours}` writes the resource; `set_day_length {seconds}` changes the speed
  (0 stops it).
- `lamp.ts`: an entity with a `PointLight` is lit from `on` (18.5) to `off` (5.5) and written
  only when it switches (events `daynight.lamp_on`, `daynight.lamp_off`).
- No engine change, no new field. A paused world stops `TimeOfDay`, so the kit's events stop
  with it.

## Why not other ways

- A script clock that writes the sun each tick: a second source of the hour beside
  `TimeOfDay`, and the sky would need the script. The resource already does both.
- Events from the engine for the hours: the resource is plain data and an event per hour would
  fill the log for games that want none. Marks are opt-in per game.

## Proof

Four reference images at 06:30, 12:00, 17:30 and 22:00 (`kits/daynight/tests`, the lamp is
lit in the last), a whole-day run with every mark, the day count and the lamp pinned, a jump
scene, a save at 05:00 that a loaded copy continues to the same hash
(`the_clock_saved_in_the_night_runs_the_same_day_after_a_load`), stability modes `kit-daynight`
and `kit-daynight-crowd`.
