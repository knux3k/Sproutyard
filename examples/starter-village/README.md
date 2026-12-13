# The Elders Garden

Play as a young traveller: gather the herbs.

This level has 5 herbs and 15 rows by 29 columns (seed 4777).

Made with the Sproutyard game starter (`game_make`, template `village`, decision 0150).

Arrows or WASD walk; walking into the villager talks. Space or pad South goes on in a conversation; arrows or the d-pad and Enter pick an answer. R restarts after a win. F1 toggles the autopilot.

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

## The village

The map legend: `#` hedge or house, `.` grass, `P` where you start, `V` the villager, `*` a pickup. The town is on the left and the field on the right; the hedge between them has a gate. The ground and the hedges are two `TileMap` entities spawned by the script; the player walks tile by tile. What the villager says is the text `TALK` in `game.ts` (the `dialogue` kit's format, `scenes/kits/dialogue/dialogue.ts`): conditions on `accepted`, `herbs` and `handed` choose the line. The three steps of the quest (talk, gather, return) are the `quests` kit's (`QUEST` in CONFIG).
