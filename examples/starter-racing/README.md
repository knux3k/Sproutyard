# Sunset Circuit

Race round the track and win.

This level has 0 lap and 10 rows by 2 columns (seed 1616).

Made with the Sproutyard game starter (`game_make`, template `racing`, decision 0150).

W/S or the triggers throttle and brake, A/D or the left stick steer, Space or pad South the handbrake (drift). R restarts after the race. F1 toggles the autopilot.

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

## The track

The map has a row for each control point of the track, in driving order: its distance from the middle in metres (the points stand at equal angles round it). A closed curve through them is the road (`Path` with a swept `PathSweep`, 12 m wide), and numbered gates (`gate0` is the line) stand across it about every 22 m: a gate counts only when it is the next one, so cutting across the infield counts nothing. You start at the front of the grid, the rivals behind you. The cars, the drift and the lap clock are the `car` kit's (`scenes/kits/car/`); a rival is the kit's driver (`bot`) with its own top speed (`cars` in CONFIG: slower than the autopilot, and the nearer to it the harder the game). Cars pass through one another (they are on a layer that touches only the ground and the gates). The race is over when the first car has finished all laps: it is won if that car is yours.
