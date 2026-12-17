# 0654: Clouds from each round world's own weather

Date: 2026-12-17. Status: accepted. Package REN-20 (decision 0335). Focuses 4 (graphics),
3 (performance), 1 (modularity).

## Context

REN-16 (decision 0598) drew the cloud layer round one round world as a shell, its cover read
from the scene's flat `Weather` field over the face strip. PHY-15 (decision 0608) gave each
round world its own `WorldWeather`, which nothing drew. The far grid's faces were read cell by
cell and clamped inside each face, so a front crossing a face edge showed a step there.

## Options

1. One shell per world, each its own pass and uniform.
2. One pass that draws up to two worlds, each with its own part of the far grid, laid nearer
   over farther in the shader.

## Decision

Option 2, for up to `CLOUD_WORLDS = 2` worlds (the first two by scene id).

- **Seam.** The renderer does not link the weather crate: engine core gains
  `WorldWeatherAccess` (`sample` by face fractions, `cells`, and `grid`, the whole grid in one
  read), which the weather module fills.
- **Far grid.** Each world has six faces of `n` cells, `n` its own weather's (at most 32;
  19 for a world without one, as before), each face inside a ring of the cells one cell past
  its edges (the place carried onto the face it lies on). The shader blends four cells inside
  a face's block, so at an edge both faces blend the same cells: no seam. The weather module
  keeps the cell map per `n` (made on first read), so a frame's read is one lookup a cell.
- **Two worlds.** The uniform gains `cloud_planet2`; `cloud_far_size.z` holds the second
  world's rows. A place belongs to the world whose ground is nearest it (density, ground
  shadow); the shell pass draws each world's look in turn (`cloud_sel`) and lays the nearer
  over the farther, so a moon's cloud passes in front of its planet's. A ray that misses a
  world costs one sphere test there. Half resolution and stereo work unchanged.
- **Upload.** The far cells go to the GPU only when they change (the weather changes once a
  pass); the buffer holds two worlds of 32 cells a face (55 KB).
- **Rain and snow.** At the eye over a round world, the rate and kind come from that world's
  weather, and drops fall along the local down; the roof map looks along it. The wind's part
  along down is left out, as its Y part is on flat ground.

## Cost

Callgrind, the layer's CPU part (`engine_render::clouds::extract`, ignored test
`extract_cost`): two worlds 0.34 M instructions a frame against 0.51 M for REN-16's flat front
(0.66x). GPU: a world adds one sphere test per pixel; a flat layer's shader work is unchanged
(the world pick returns at once with no round world).

## Consequences

- Example `world-clouds` (planet and moon, references from orbit and from the ground),
  stability mode `render-3d-world-clouds`.
- REN-16's round reference (`clouds-above-round`) stays within tolerance: the rings change
  cells along edges only.
- Not done: more than two worlds; lightning and storm volumes. The drop box round the eye is
  still offset along Y (2 m), not the local up.
