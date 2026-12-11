# Slime Keep

Play as a stone watchtower with a glowing blue orb: hold off every wave and earn the gold coins, avoid a green slime blob.

This level has 0 gold coins and 13 rows by 18 columns (seed 4777).

Made with the Sproutyard game starter (`game_make`, template `tower`, decision 0150).

WASD, arrows or the left stick move the cursor; Space or pad South buys the chosen tower there; Tab or the left trigger switches tower; X or pad West sells the one under the cursor; N or the right trigger calls the next wave early. R restarts after a win or loss. F1 toggles the autopilot.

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

## Waves and towers

Enemies leave the gate (`S`) and walk the path (`=`) to the base (`B`); every one that arrives costs lives (`leak` in CONFIG). Towers go on open ground (`.`; `o` is rock): a `dart` tower is cheap and quick, a `cannon` is dear, slow and hurts everything near its target (`splash`). Every kill pays gold; every wave started pays `waveBonus`. The game is won when the last wave is dead and lost when the lives run out. `waves` lists grunts, runners and brutes per wave; `TOWERS` and `ENEMIES` hold the tuned numbers. `plan` is the autopilot's stated placement: the towers it buys, in order (`c` column, `r` row of the map). Selling gives back `sellBack` of the price.
