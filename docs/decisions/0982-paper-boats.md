# 0982: Paper Boats, a proof game of the fluids

Status: accepted. Builds on 0719 (fluids), 0483 (bodies in fluid) and 0980 (water in a page).

## Problem

Many Hands (0980) uses one fluid as a means. No game used bodies carried by a fluid, several
kinds in one field, one dissolving in another, or a meeting between two.

## Decision

- `games/paper-boats`: a lake behind a bank, a hillside, lava and five boats. The player edits
  the ground and adds fluid; every movement of water and boats is the engine's own.
- Lava that meets water becomes ground: the script removes the fluid and raises the terrain by
  its volume. `fluid_meet` tells a meeting once, when it begins, so the script also looks along
  the lava's path twice a second for what still lies under water.
- The spring is a level, not a rate: it refills the lake to where it began. A closed lake never
  spills over, and an open one runs for good.
- A boat burns only where there is more lava than water about it, since the last of a lava
  stream lies on the bed under the water.

- Six levels, each a scene of its own and one entry of `tools/land.py`: its ground, its rules and
  the test player's plan. The rules get harder (limited strokes, boats that do not return, houses
  that must stay dry), not the numbers of the simulation.

## Checked

`level1` to `level6`: the test player wins each, state hash pinned. `careless3` and `careless4`:
opening the lake and nothing else loses. The short ones are in `tests/`. The rest, with the long
one of Many Hands, are in `playthroughs/`: a debug build takes minutes over them, so CI plays
them once in its release build (`long_playthroughs_pass`, ignored elsewhere). The page was played by
touch at phone size and by mouse at a wide one in headless Chromium.
