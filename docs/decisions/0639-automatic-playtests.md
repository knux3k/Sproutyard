# 0639: Automatic playtests: a goal file, four players and one report

Date: 2026-12-09. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

The starter proves its templates winnable with an autopilot written inside each game script
(decision 0150). A game made any other way has no such proof, and nothing says where players
die or get stuck. Package TLS-7 asks for a goal in a test file, players that need no code
from the game, and one operation that plays seeds times players and reports numbers.

## Options

1. A goal inside `*.test.json` (one more key of the scenario). A scenario is one input and
   one end state; a playtest is many runs whose players choose input as they go. They would
   share a file and no code.
2. Its own file, `tests/*.playtest.json`, next to the scenario tests, read by its own
   operation. `test_run` keeps its meaning and ignores the new suffix.
3. For the explorer: a count-based walk with no state restore (one ordinary play per seed),
   or a search that keeps saved states of the places it reached and returns to them.

## Decision

Option 2, read by `playtest_run`, the name the package gives. The area rule would put it in
the `test` group of the `core` preset, but its schemas are about 6 KB and the core listing
is sent to every session; the group `playtest` keeps the core listing as it is, and the
test skill points at it.

- The goal file names the scene, seeds, a tick limit per run, the win and lose rule (an
  event kind, or a field of an entity by id or name, compared as in `test_run`), the actions
  a player has with their values (at most 64 combinations), the entity whose position is
  "where the player is" (by name), the pickups (by name), the events that count as deaths,
  the cell size of the map of places, the decision period, and optionally `toward` (an
  entity the explorer may head for) and `budget`.
- Players. `random` holds a seeded random choice for one period, in one ordinary play.
  `script` runs a TypeScript bot on an extra entity added to the scene; it reads state with
  the normal script API and writes `self.state.press`, which becomes the next period's input.
  `input` replays a file, such as a template's autopilot key. `explorer` is the search of
  option 3: the count-based walk was tried first and lost every platformer run (it chooses
  at random at every new cell and pays a life for each mistake).
- The explorer keeps an archive keyed by (cell, pickups taken), each entry a saved state
  (`Sim::save_state`, scene text deflated: about 18 KB instead of 380 KB for a starter
  platformer, at most 64 MB a run). Each branch returns to an entry and plays held random
  choices for up to 12 periods; a death ends the branch. Three rules take turns choosing the
  entry: least chosen with the most pickups taken, least chosen in the places seen least, and
  with `toward`, least chosen nearest that entity. No one rule won both the maze (needs every
  pickup) and the platformer (needs distance; optional pickups lure). Measured on freshly
  made starter games (release, one 4-core container): with a choice every 6 ticks and a budget
  of 8 x the level's ticks it wins maze, platformer and the marble toy on 3 of 3 seeds each,
  in about 80 s a game with all three players. Its `ticks_to_win` is game time on the path
  that won.
- Every choice enters as direct action events, so a run is recorded input. After a restore
  every action is let go for one tick, so a held button is pressed again (a jump needs the
  edge).
- What a run measures: win or loss and the tick; deaths with the position before the tick
  of the death event; stalls; dead ends; pickups present at the start that no run removed;
  visits per cell for one heat-map PNG. For the random player a stall is `stall` ticks with
  no new cell, and a dead end is a stall in which every choice was tried in every cell stood
  in and those cells are fewer than the run has seen; the run then ends as `trapped`. For the
  explorer a dead end is a well-tried place (4 branches, one survived) from which every place
  the seen moves lead to is also well tried and neither the start nor the win is among them.
  A first rule (cannot get back to the start) named high platforms of a one-way level, whose
  way back the explorer never walked; the closure rule does not.
- The answer is per player over all seeds, lists capped at 5, positions rounded to the cell
  (well under 2 KB with three players). Bounded by ticks and budget per run and `seconds`
  (default 120) per call; a call cut by time says `cut_short`, and only then may two calls
  differ. Every table is a sorted map and each player draws from its own generator seeded by
  the run's seed and the player's place in the list.

## Focuses

1. Modularity: a game gets a playtest by writing one JSON file; a smarter player is a script
   of the game's own, with no engine change.
2. Limited context: one bounded answer; the heat map is a file the agent opens only if it
   wants a picture.
3. Performance: a run of an ordinary player costs its ticks plus a name lookup per tick. The
   explorer's cost is its budget plus a save (about 16 ms) per new place and a restore
   (about 10 ms) per branch on a starter platformer; it is a test tool and runs outside the
   frame.
