# 0639: Automatic playtests: a goal file, three players and one report

Date: 2026-12-09. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3 (performance).

## Context

The starter proves its templates winnable with an autopilot written inside each game script
(decision 0150). A game made any other way has no such proof, and nothing says where players
get stuck or die. Package TLS-7 asks for a goal in a test file, players that need no code
from the game, and one operation that plays seeds times players and reports numbers.

## Options

1. A goal inside `*.test.json` (one more key of the scenario). Scenario runs are one input
   and one end state; a playtest is many runs with players choosing input as they go, so the
   two would share a file but no code.
2. Its own file, `tests/*.playtest.json`, next to the scenario tests, read by its own
   operation. Scenario files keep their meaning; `test_run` ignores the new suffix.
3. Players as code inside the engine only (no bot scripts). A game that wants a smart player
   would then need a Rust change.

## Decision

Option 2, with three kinds of player and one more that replays a file.

- The goal file names the scene, seeds, a tick limit per run, the win and lose rule (an
  event kind, or a field of a named entity compared as in `test_run`), the actions a player
  has (each with the values it may set), the entity whose position is "where the player is"
  (by name), the names of pickups, the events that count as a death, the cell size of the
  map of places and the decision period in ticks.
- Players: `random` (holds a seeded random choice of action values for one period);
  `explorer` (count based: in its cell it takes the choice tried least there, and prefers
  choices that led to the least visited cells; no state restore, so it costs one run);
  `script` (a TypeScript file run on an extra entity added to the scene; it reads state with
  the normal API and writes `self.state.press = { action: value }`, which the playtest feeds
  as input for the next period); `input` (replays an input file, such as a template's
  autopilot key).
- Every choice enters as a direct action event, so a run is recorded input like any other.
- What a run measures: win or loss and the tick; deaths with the player's position; stalls
  (no cell new to this run for `stall` ticks) with the cell where they began; dead ends
  (during a stall the explorer tried every choice in every cell it stood in, every one led
  back into that set, and the set is smaller than the cells this run has seen: the player
  cannot get back), after which the run ends; pickups present after the first tick that were
  never removed in any run. One heat map PNG counts visits per cell over every run.
- The report is per player over all seeds, with lists capped at 8 entries, positions rounded
  to the cell. Bounded by ticks per run and by `seconds` for the whole call; a call cut by
  time says so (`cut_short`), and only then may two calls differ.
- The explorer keeps its tables in sorted maps and draws from its own generator seeded from
  the run's seed and the player's index, so the same seed gives the same report.

## Focuses

1. Modularity: a game gets a playtest by writing one JSON file; a smarter player is a script
   of the game's own, with no engine change.
2. Limited context: the answer is a summary within the 2 KB rule; the heat map is a file.
3. Performance: a run costs the ticks it plays plus a name lookup every period; no snapshots.
