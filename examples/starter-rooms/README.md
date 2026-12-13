# Mansion Of Locks

Explore the rooms and find the keys, then reach the goal.

This level has 0 keys and 9 rows by 33 columns (seed 4334).

Made with the Sproutyard game starter (`game_make`, template `rooms`, decision 0150).

WASD or the left stick walk; the mouse, the right stick or the arrow keys look; Shift or the left stick button runs; Space or pad South jumps; Ctrl, C or pad East crouches; E or pad West uses what the prompt names. R restarts after a win. F1 toggles the autopilot.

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

## Rooms

The map legend: `#` wall, `o` pillar, `.` floor, `P` where you start, `n` a note, `k` a key, `c` a chest that holds a key, `l` a lever, `D` a locked door, `G` the exit. Rooms are joined in a row: the door after a room opens when its key is used (or its lever pulled), and the exit is in the last room. The note in each room says how to open that room's door. Walking, looking, crouching and the interact ray are the `characters` kit's (`scenes/kits/characters/`), the prompt and highlight the `interact` kit's: their numbers are in `PLAYER` and `INTERACT` in CONFIG.
