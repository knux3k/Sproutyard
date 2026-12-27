# 0987: Fluid Lab, a proof game of a simulation inside one job

Status: accepted. Builds on 0754 (jobs in a page) and 0986 (job images).

## Problem

The engine's fluid module (0719) is columns of water over ground. A sandbox seen from the side,
where fluids stack, drip, boil and rise, needs another model, and no game had yet put a whole
simulation in a job.

## Decision

- `games/fluid-lab`: up to 18,000 particles that carry kind, speed and heat, and a grid that makes
  their speeds free of divergence (FLIP). Each face of the grid moves as easily as the matter at it
  is light, so oil floats and mercury sinks without a rule for each pair.
- Frozen matter is the same particles, held together as rigid bodies found anew each tick, so ice
  floats and stone falls. Heat runs through the grid; a change of state takes up or gives off its
  own heat before the temperature moves on.
- It stays in the game, as TypeScript, and not in the engine: it is one look at fluids, and it
  shows how far a job goes without Rust.
- The job's own picture is four images; one shader draws the tank from them.
- An upright screen gets a coarser tank (6,200 cells, not 7,900): it is most likely a phone.
- Particles are spread every other tick. It looked the same and saved a tenth of a full tank's tick.

## Checked

`volcano`, `quench` and `nitro` (state hashes pinned), and the page at phone size with touch in a
headless browser. Not checked: its speed on a phone, its sounds by ear.
