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
- Powder is particles in the same solve that may also rest: a grain with firm ground under it and
  no steep side keeps still, which is all that tells a pile of sand from water. A cell that holds
  both grains and liquid is thick and parts slowly: slush. No kind needs a rule for a mixture, so
  each keeps its own reactions in it.
- It stays in the game, as TypeScript, and not in the engine: it is one look at fluids, and it
  shows how far a job goes without Rust.
- The job's own picture is four images; one shader draws the tank from them.
- An upright screen gets a coarser tank (6,200 cells, not 7,900): it is most likely a phone.
- Speed: the pressure solve starts from the last tick's pressure and needs half the passes;
  spreading particles and conducting heat take turns; only the colour of matter is drawn every
  tick. Together about a quarter off a full tank's tick, measured in one container.
- When one tick alone fills a frame, the page feeds the engine a slower clock, so a crowded tank
  runs slower instead of the frames piling up ticks.

## Checked

`volcano`, `quench`, `nitro`, `crush` and `sodium` (state hashes pinned), and the page at phone
size with touch in a headless browser. `proof-fluid-lab` and `proof-fluid-lab-render` pass. The
first allows 48 MiB of growth: memory steps up once after the warm-up, by 32.0 MiB at 600 ticks
and 32.2 at 4,000, so it does not leak. What takes that step was not traced; the arrays are 5 MB.
Not checked: its speed on a phone, its sounds by ear.
