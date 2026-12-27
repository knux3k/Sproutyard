# Fluid Lab (particle fluids in a job, 2D, runs in a browser)

A tank to play in: water, lava, oil, acid, liquid nitrogen, honey, wax, mercury and nitro. They
float and sink by weight, freeze, boil, burn, eat walls and set each other off. No goal.

Controls: drag with a finger or the mouse to use the tool that is lit. Heat, Cool and Stir act on
what is there; Wall, Burner, Chiller, Tap and Drain stay in the tank. Tanks (T) lists seven ready
ones, Heat view (H) shows temperatures, Space pauses.

| File | What it is |
| --- | --- |
| `scenes/jobs/fluid.job.ts` | The whole simulation, and the pictures it is drawn from. |
| `scenes/scripts/lab.ts` | Screen layout, input, sounds; hands the brush to the job each tick. |
| `scenes/scripts/kit.ts` | The tools and what each tank starts with. |
| `scenes/shaders/tank.wgsl` | Draws the tank from the job's four images (`JobImages`). |
| `tools/art.py`, `tools/scene.py` | Plates, icons and sounds made in code; the scene recipe. |
| `web/index.html`, `web/make.sh` | A page that plays the web package from any static host. |
| `tests/volcano` | Lava runs into the sea, which boils. |
| `tests/quench`, `tests/nitro` | Lava poured into water; nitro set off with heat. |

Proves: a simulation of thousands of particles written as one job, job arrays shown as images,
one layout for upright and wide screens, in a browser.
