# Slime Siege

Play as a little round robot: survive the waves and grab the repair kits, avoid a green slime blob.

This level has 2 repair kits and 16 rows by 24 columns (seed 3106).

Made with the Sproutyard game starter (`game_make`, template `arena`, decision 0150).

WASD, arrows or the left stick move; the mouse or the right stick aims; the left mouse button, the right trigger or the right stick fires; Space, Shift or pad South dodges. R restarts after a win or loss. F1 toggles the autopilot.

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

## Waves

Enemies come out of the gates (`S` on the map) in waves; `waves` in CONFIG lists how many chase and how many shoot in each. The game is won when the last wave is cleared and lost when the player's health runs out. The pickups (`*`, health packs) heal one point each, and so does every cleared wave (`waveHeal`). Movement, aim and dodge are the `topdown` kit's (`scenes/kits/topdown/`), the gun the `weapons` kit's, the enemies the `enemies` kit's: their numbers are in `PLAYER`, `GUN` and `ENEMY` in CONFIG.
