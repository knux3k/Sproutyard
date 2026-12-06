# 0674: Scoreboard kit: score, lives, timer and HUD texts

Date: 2026-12-06. Status: accepted (KIT-14). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `scoreboard` keeps `{score, goal, lives, lives_max, timer, limit, time, running,
  over}` in `self.state.board` of one rules entity (tag `rules`), so saves, replays and hashes
  see it. `scoreboard.ts` is the module, `rules.ts` the whole script.
- Events at limits, each at most once: `board.goal` (score reaches `goal`), `board.out` (no
  lives left), `board.time_up` (a `down` timer reaches 0, an `up` timer reaches `limit`).
  After one of them the board is `over`: further score, life and timer changes are ignored
  until `reset`. Every change also emits `board.score` or `board.life`.
- The timer adds `engine.dt` in the rules script's own update. A paused game runs no such
  update (CORE-1), so a pause is never counted; the scene proves it with a 30 tick pause
  that moves the 3 s timer's end from tick 180 to 209.
- The HUD is three prefabs of one script, `hud.ts` (`show` is score, lives or time as m:ss),
  anchored to the top left, top and top right. It finds the rules entity by tag once, then
  by id, and writes its text only when the value changes. Fitting any window is the
  engine's `ScreenUiScale` resource (UI-2) in the scene, not code in the kit; three
  reference images (320x180, 640x360, 960x540) show the same layout.

## Why

- A pause that counts would make a timed level unfair; using the script's own update gets
  it right with no code that knows about pause.
- Events fire once so a game can end a level on them without a guard of its own.

## Rejected

- A HUD that draws the numbers from the engine side: a kit is scripts, prefabs and scenes
  only (kits.md, area rules).
- Counting wall-clock time: not replayable and it would count a pause.

## Consequences

- Cost (release build, 4-core cloud container): 100 boards with 3 HUD texts each 5.4 ms p50 a
  tick, mostly the engine's cost of a script turn.
- A game that needs a second timer (a cooldown) uses `after` or its own state; this timer is
  the level's.
