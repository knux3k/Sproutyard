# 0891: Ground that changes far from every player, planned as WLD-28

Date: 2026-12-24. Status: accepted. On decisions 0375/0376 (tiled ground), 0652 (coarse reads
over unloaded tiles), 0377 (world cells), 0890 (shared play and anchors), 0877 (WLD-27) and
0808 (PHY-19). Focuses 1 (modularity: one write path for three uses), 3 (performance).

## Problem

A large shared world wants ground that changes where no player is: water wearing the ground
slowly everywhere, slides, digging in places nobody watches. Coarse change spread over many
ticks is enough, the same on every machine, as long as the ground is right when a player
arrives. Today a stroke over a tile that is not loaded is refused. Every machine makes the
same refusal (0890), so nothing drifts, but nothing changes either.

## What the code does (main 0869675d)

- Tiles load round every `StreamAnchor`, at most two a tick. Measured in a release build on
  the cloud's 4 cores, 64 m tiles of 1 m vertices with empty cells:
  - radius 40 m: 4 tiles, about 4 MB, loaded in 13 ms over 3 ticks;
  - radius 100 m: 16 tiles, 8 MB, 47 ms over 9 ticks;
  - radius 200 m: 44 tiles, 20 MB, 133 ms over 23 ticks;
  - eight players at 100 m: 118 tiles, 54 MB, 368 ms over 60 ticks.
  A tile is about 460 KB: a 50 KB height grid, plus colliders and four mesh levels. Loading
  makes ticks of 2 to 3 ms; loaded ground costs about 0.02 ms a tick. Each anchor also wakes
  everything in its cells at full rate, which is the larger cost.
- Coarse reads over unloaded tiles (16 by 16 samples a tile, kept up to 4,096 tiles) are a
  pure function of the component and its edits. Fluids, weather and far stand-ins read
  through them.
- WLD-27 plans "set heights in a rectangle" with capped rebuilds, and PHY-19 plans a bulk
  seam of whole steps for wear by water. Neither writes unloaded ground.

## Decision

- One package, WLD-28 in `docs/ai/roadmap/world-2.md`, number 0892. It waits for a game's ask.
- One write path for all three uses: PHY-19's bulk seam (`GroundBulk`) on the coarse lattice
  of the tiled ground. It writes to the fine grid of a loaded tile, spread exactly. It writes
  to a far store per coarse sample on an unloaded tile. The store is scene
  state: hashed, saved as parts, and sent in a joiner's snapshot.
- Exact amounts: the unit is the vertex step, an integer. A coarse cell owns its vertices
  half-open across tile edges. An unloaded tile keeps each cell's lowest and highest fine
  height, so a write takes only what is sure to fit. The report gives the amount really
  moved, which is exactly what lands at load.
- What moved: one list per tick, `GroundChanges` (cell, signed steps, mm³, height after),
  for every kind of ground change. A game with its own layers reads it in Rust or a script,
  the same on every machine. The far store is then 2 KB a written tile (8 MB at most for
  4 km), a new save part kind that old saves load without.
- Coarse reads add the far store at once, so water, weather, navigation and far stand-ins
  see the change before a player comes. A tile that loads folds its store into one bulk edit
  in the fixed step, so every machine gets the same bytes.
- Rejected: loading a tile for each far write (about 460 KB and 3 ms each), a small anchor
  per busy place as the general answer (it wakes all of the place's contents on every
  machine), and exact fine detail far away (nobody asks for it).

## For games now

A few busy places may hold a small anchor of their own, at the costs above. For slow change
in many places, wait for WLD-28.
