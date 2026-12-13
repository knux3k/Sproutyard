# The Lamp Keeper

Follow the story to its true ending and find the ending, then reach the goal.

This level has 12 ending and 122 rows by 88 columns (seed 1515).

Made with the Sproutyard game starter (`game_make`, template `story`, decision 0150).

Space, Enter or pad South shows the rest of a line and goes on; Up and Down (or the stick or pad) pick a choice, Enter or pad South takes it; the mouse clicks both. R starts the story again. F1 plays the route to the true ending, F2 to F4 the routes to the other endings.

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

## The story

The map is the story's text, one row per line, in the `dialogue` kit's format (`scenes/kits/dialogue/dialogue.ts` has it in its header): `== name` starts a node, `Speaker: words` is a line, `~ add kind 1` an effect, `* words -> node` a choice. Each scene (`act1`, `act2`, ...) offers three ways to act; a choice adds one to `kind`, `bold` or `wary`. The last scene jumps by those counts: a strict majority of one of them gives its ending, anything else the fourth (the crossroads). `trueEnding` in CONFIG names the one that wins (the game records `won` there); the others end the story and R plays it again. `routes` lists the node each autopilot route takes in every scene: the proof read the text back and found a route to every ending (F1 the true one, F2 to F4 the others). The scene, the portraits (your own and the guide's, the `player` and `guide` slots) and the place's backdrop change with the scene.
