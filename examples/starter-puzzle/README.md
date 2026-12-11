# Crate Escape

Play as a little round warehouse robot: push all the crates.

This level has 3 crates and 9 rows by 10 columns (seed 3086).

Made with the Sproutyard game starter (`game_make`, template `puzzle`, decision 0150).

WASD, arrows or the left stick move one tile and push the crate in front; Z or pad West undoes the last move. R restarts. F1 toggles the autopilot.

## Files

- `brief.json`: the whole design (template, words, colors, one line per asset slot, seed).
- `scenes/scripts/game.ts`: the game. `game_make` rewrites only its CONFIG block.
- `build.ops.json`: the scene recipe, rebuilt by `game_make`. Put your own scene operations in
  `custom.ops.json` (same format); they run after it.
- `assets/generated/*.recipe.json`: art still to generate (`sproutyard generate run`).
- `tests/`: the autopilot wins (`autoplay.test.json`); doing nothing does not (`idle.test.json`);
  `main.playtest.json` lets `playtest_run` play it without the autopilot (win rate, deaths, dead ends).

## Change it

Edit `brief.json` (for example `pickup_count`, `enemy_count`, `words`, `seed`), then `sproutyard op game_make '{"path": "<this folder>", "refresh": true}'` from the
parent project. After `sproutyard generate run`, the same refresh swaps the placeholders for the
generated art and re-pins the tests.

## Menus

The game starts on `scenes/title.scene.json` (the `menus` kit, `scenes/kits/menus/`): New game, load, settings and credits. Esc or Start pauses in play. Change the look in `scenes/kits/menus/theme.ts`; `kit_status` shows what you edited.

## Board

The map legend: `#` wall, `.` floor, `t` target, `*` crate, `@` where you start (`+` when that tile is a target). You push one crate at a time and cannot pull; a crate stuck in a corner can only be fixed by undo (`Z`) or restart (`R`). `solution` in CONFIG is the solver's move list (`u` north, `d` south, `l` west, `r` east) and `par` its length: the autopilot plays it, so every level is proven winnable. The solver is push-optimal, not move-optimal, so a person may beat `par`.
