# Neon Duel

Play as a cheerful card player in a waistcoat: outplay the computer and win the cards, avoid a grumpy wandering monster.

This level has 12 cards and 12 rows by 6 columns (seed 7102).

Made with the Sproutyard game starter (`game_make`, template `cards`, decision 0150).

WASD, arrows or the left stick move the cursor on the board; Q and E (or the pad shoulders) pick a card from your hand; Space, Enter or pad South places it. R starts again. F1 toggles the autopilot.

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

## Cards and rules

The map has one row per card: `*p3718` is one of yours with north 3, east 7, south 1, west 8; `*o` rows are the computer's. Your hand is on the left and the computer's on the right, all face up. You go first and then you take turns. A card you place turns every enemy card next to it whose edge facing yours is lower than your edge (strictly: a tie holds). Turned cards turn nothing further. When every cell is full the side with more cards on the board wins; a tie is a loss. `policy` in CONFIG is the computer's rule: `first` plays its first card on the first free cell (easy); `greedy` plays the move that turns most cards, ties to the lower card and then the lower cell (normal and hard). `plan` is the autopilot's line, a card of your hand and a cell (row times columns plus column) per turn: the search proved it wins against that rule.
