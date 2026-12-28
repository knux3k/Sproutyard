# 0987: Fluid Lab, a proof game of a simulation inside one job

Status: accepted. Builds on 0754 (jobs in a page) and 0986 (job images).

## Problem

The engine's fluid module (0719) is columns of water over ground. A sandbox seen from the side,
where fluids stack, drip, boil and rise, needs another model, and no game had yet put a whole
simulation in a job.

## Decision

- `games/fluid-lab`: up to 16,000 particles that carry kind, speed and heat, and a grid that makes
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
- What is only used within a tick (the grid's work space) is a `read` array: a page copies it in
  and never back. Copying was a sixth of a tick in a page.
- Lean mode, for a machine that falls behind: the fluid takes one step as long as two ticks, and
  its picture is drawn on the ticks between. The page measures what a tick costs it and holds an
  action (`lean`) to ask for it, so a recorded run replays the same.
- When that is not enough, the page feeds the engine a slower clock, so a crowded tank runs slower
  instead of the frames piling up ticks.
- A frozen body moves by the speed the solve left it, and its weight counts from the next one.
  Weighed first, a standing block sank into the floor a little each step and leaned over.

- What a kind is (weight, heat, what it becomes, colour) is one row of a table, room for 64. What
  two kinds do to each other is written out in `react`, by the one that acts. Runs of kinds
  (liquids, bricks, powders, gases) are told apart by number.
- A tile shows what it pours, lying in it, so colour is kept for materials and one accent for what
  is chosen. Tiles fill the tray, so a tab with few things has big ones; each size is drawn as its
  own picture, since a screen image has no frame that keeps its corners.
- The page's loading screen is four fluids stacked by weight, one for each quarter of the download.

## Checked

`volcano`, `quench`, `nitro`, `crush`, `sodium`, `foam`, `foundry`, `paused`, `fan` and `stir` (state hashes pinned), and the page at phone
size with touch in a headless browser. `proof-fluid-lab` and `proof-fluid-lab-render` pass. The
first allows 48 MiB of growth: memory steps up once after the warm-up, by 32.0 MiB at 600 ticks
and 32.2 at 4,000, so it does not leak. What takes that step was not traced; the arrays are 5 MB.
Not checked: its speed on a phone, its sounds by ear.
