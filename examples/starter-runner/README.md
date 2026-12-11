# Fox Dash

Play as a small quick fox: run, jump and grab the acorns, avoid a flapping crow and reach a tall checkered finish banner.

This level has 85 acorns, 2 enemies and 12 rows by 303 columns (seed 3731).

Made with the Sproutyard game starter (`game_make`, template `runner`, decision 0150).

Space/W/Up jump (hold for a long jump, tap for a hop); the hero runs by itself. R restarts when the run is over. F1 toggles the autopilot.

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

## The run

The speed rises with the distance (`speedStart` to `speedTop` over the first `ramp` metres in `game.ts`'s CONFIG). The finish banner stands at `distance` metres: passing it wins, and the run goes on (the stretch from `loopStart` to the banner repeats at top speed) until the lives are gone. Gaps and spikes are sized and spaced for the speed where they stand, so each one can be jumped; a flier hangs where only a needless jump reaches it. The jump (coyote time, jump buffer, lower jumps when let go early) is the `platformer` kit's (`scenes/kits/platformer/move.ts`); `MOVE` in `game.ts` holds this game's numbers.
