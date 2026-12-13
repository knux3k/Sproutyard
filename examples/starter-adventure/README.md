# Keys of the Old Keep

Play as a little knight: find the keys, open the doors and collect the gems and reach an iron-bound dungeon door.

This level has 9 gems and 13 rows by 13 columns (seed 4311).

Made with the Sproutyard game starter (`game_make`, template `adventure`, decision 0150).

WASD, arrows or the left stick walk (relative to the camera); Shift or the left stick's click runs; Space or pad South jumps; the mouse or the right stick turns the camera. R restarts after a win. F1 toggles the autopilot.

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

## Level

The map legend: `#` wall, `.` floor, `@` where you start, `G` the goal, `*` a coin, `a` `b` `c` keys and `A` `B` `C` the doors they open, `o` a plate and `D` the gate the plates open (all of them), `^` a low wall in a doorway to jump. One tile is two metres. The rooms and their doorways form a tree, so there is one way to the goal; the doors on it are locked or gated and each key or plate lies in a room you can reach before its door. `route` in CONFIG is the order the autopilot visits them in (keys, plates, then the goal): it walks there by the map, so every level is proven winnable. Walking, jumping and the camera are the `characters` and `cameras` kits' (`PLAYER` and `CAMERA` in CONFIG); the knight's clips play through the `locomotion` kit's graph; keys and doors are the `pickups` kit's, plates and the gate the `mechanisms` kit's.
