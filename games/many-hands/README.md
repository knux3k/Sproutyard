# Many Hands (time loop, 3D, runs in a browser)

A dry yard, five sleeping trees, one spring and one minute. Draw a line and your gardener digs
it; water runs the way you drew it. When the day ends it starts over, and the earlier yous do
again what they did, beside you. One day alone wakes two trees; three good days wake all five.

Controls: draw with a finger or the mouse; the buttons at the bottom (or keys 1, 2, 3) choose
Dig, Bank and Seed, X stops the gardener, F runs the day faster, Enter is a panel's first button.

| File | What it is |
| --- | --- |
| `build.ops.json` | The recipe of `scenes/main.scene.json` (`batch_run`), written by `tools/scene.py`. |
| `scenes/scripts/game.ts` | Days, screen, camera, input. What outlives a day is in `engine.game`: `day`, `tapes`. |
| `scenes/scripts/hands.ts` | A gardener. A day is a string of samples; you and every past you run it through the same code. |
| `scenes/scripts/garden.ts` | What water does: plants drink and flower, trees wake, moss grows. |
| `scenes/scripts/plan.ts` | The test players' lines (keys F1 and F2). |
| `tools/` | The ground's shape, the Blender models (`models.py`), plates and sounds, all made in code. |
| `web/index.html`, `web/make.sh` | A page that plays the web package from any static host. |
| `playthroughs/play.test.json` | Two trees a day with the earlier yous: all five awake on day 3. |
| `tests/alone.test.json` | Every line drawn on day 1: time runs out with one to three trees awake. |

Proves: terrain edited in play, the height-field fluid, touch and mouse drawing on the ground,
one scene reloaded with state kept across it, deterministic replay of recorded input inside the
game, the web build with terrain and water (decision 0980).

Rebuild after a change of shape: `python3 tools/ground.py && python3 tools/scene.py`, delete the
scene, then `sproutyard --project games/many-hands op batch_run '{"file":"build.ops.json"}'`.
