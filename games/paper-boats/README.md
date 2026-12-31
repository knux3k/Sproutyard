# Paper Boats (water, 3D, runs in a browser)

A lake held back by earth, a hillside, a stream of lava and five paper boats that want the sea.
Cut the lake open and the water does the rest: it finds its way down, carries the boats, turns
the lava to stone and floods houses that stand in its way. Six hillsides, each harder: a ready bed,
lava across it, a bed that leads to a village, two volcanoes, a ridge, a mountain on fire. Later
ones limit digging, keep burnt boats and ask for dry houses. Three stars each.

Controls: drag with a finger or the mouse; the buttons at the bottom (or keys 1 to 4) choose Dig,
Raise, Pour and Ink, R restarts, L lists the levels, Enter is a panel's first button.

| File | What it is |
| --- | --- |
| `build.ops.json` | The recipe of every scene (`batch_run`), written by `tools/scene.py`. |
| `scenes/main.fluids.json` | Water, ink that dissolves in it, and lava that meets it. |
| `scenes/scripts/game.ts` | The tools, the boats, the spring and the sea, lava to stone, the test player (key F1). |
| `scenes/scripts/screen.ts` | Plates, labels and panels. |
| `tools/land.py` | The levels: their ground, rules and the test player's plan. |
| `tools/` | The ground's images, the Blender models (`models.py`), plates and sounds, all made in code. |
| `web/index.html`, `web/make.sh` | A page that plays the web package from any static host. |
| `tests/level1`, `playthroughs/level<n>.test.json` | The test player (key F1) follows the level's plan and wins. |
| `tests/pour` | A finger held on the hillside: the jug pours, and the water meets lava. |
| `tests/careless4`, `playthroughs/careless3.test.json` | A player who only opens the lake (key F2) loses levels 3 and 4. |

Proves: rigid bodies carried by a fluid that runs over ground edited in play, three kinds of
fluid in one field, one dissolving in another, a meeting turned into ground, in a browser.

Rebuild after a change of shape: `python3 tools/ground.py && python3 tools/scene.py`, delete the
scenes, then `sproutyard --project games/paper-boats op batch_run '{"file":"build.ops.json"}'`.
