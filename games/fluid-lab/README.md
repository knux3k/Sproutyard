# Fluid Lab (particle fluids in a job, 2D, runs in a browser)

A tank to play in: 14 liquids, eight solids that pour as bricks or as powder, ten more powders and
four gases, on tabs. They float and sink by weight, freeze, boil, burn, eat walls and set each other off;
grains pile up, and in a liquid make slush. Stirring crushes bricks. No goal.

Controls: drag with a finger or the mouse to use the tool that is lit. Heat, Cool and Stir act on
what is there; the blocks (walls, metal, burner, chiller, fuse, fan), Tap and Drain stay in the tank. Tanks (T) lists 12 ready
ones, Heat view (H) shows temperatures, Space pauses.
Placing, erasing and stirring still work while paused.

| File | What it is |
| --- | --- |
| `scenes/jobs/fluid.job.ts` | The whole simulation, and the pictures it is drawn from. |
| `scenes/scripts/lab.ts` | Screen layout, input, sounds; hands the brush to the job each tick. |
| `scenes/scripts/kit.ts` | The tools and what each tank starts with. |
| `scenes/shaders/tank.wgsl` | Draws the tank from the job's four images (`JobImages`). |
| `tools/art.py`, `tools/tanks.py`, `tools/scene.py` | Tiles, icons and sounds made in code; the tank menu's pictures, cut from screenshots; the scene recipe. |
| `tools/card.py` | The engine's start card (decision 0940) as the page's SVG: the web build does not draw it yet. |
| `web/index.html`, `web/make.sh` | A page that plays the web package from any static host. |
| `tests/volcano` | Lava runs into the sea, which boils. |
| `tests/quench`, `tests/nitro` | Lava poured into water; nitro set off with heat. |
| `tests/stir` | Water dragged along by stirring while paused. |
| `tests/fan` | A fan, aimed by dragging, bends a stream of lava. |
| `tests/paused` | A block, a pour and the eraser while paused. |
| `tests/foam`, `tests/foundry` | Vinegar on baking soda; a fuse lights thermite, which melts to iron. |
| `tests/crush`, `tests/sodium` | A brick of stone stirred to powder; sodium dropped into water. |

Proves: a simulation of thousands of particles written as one job, job arrays shown as images,
one layout for upright and wide screens, in a browser.
