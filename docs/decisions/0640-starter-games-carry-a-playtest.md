# 0640: Starter games carry a playtest goal

Date: 2026-12-09. Status: accepted. Focuses 1 (modularity), 2 (limited context).

## Context

Package TLS-7 asks that both starter games be won by a playtest as their autopilots win
them, and that every game get numbers like the starter's proof. A made game should have the
goal file ready, so `playtest_run` works in it with no arguments.

## Decision

- `game_make` writes `tests/main.playtest.json` (`template::playtest_goal`): the shared win
  rule (event `won`) and lose rule (`ScriptState.data.result` of the game entity is `lost`),
  `move_x` plus the template's own actions with the values their bindings give, the player,
  the pickups, the template's death events, `toward` the entity named `goal`, three seeds,
  the level's proof budget as `ticks`, a choice every 6 ticks and 8 x the ticks as the
  explorer's budget. Players: the autopilot's key replayed as input (the yardstick), the
  explorer and a random player.
- `TemplateDef` gains `deaths`: the script events that cost a life (`caught`, `hurt`,
  `fall`), so shared code still names no template. Adding a template is still its folder and
  one registration line.
- The README's file list names the goal file. The starter digest of decision 0663 moves
  because made games gain one file and one README line; no level, script, scene or pinned
  hash changes.
- Proof: `cargo test --release -p engine-cli --test playtest -- --ignored` makes the maze and
  the platformer from the starter's prompts and plays their own goal files: the explorer wins
  both on 3 of 3 seeds, and the replayed autopilot wins every seed, seed 1 at the time
  `game_make` measured. It takes about 3 minutes in release, so it runs in CI's budget job
  next to the other release-only checks, not in the debug suite.
