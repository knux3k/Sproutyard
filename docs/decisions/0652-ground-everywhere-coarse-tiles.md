# 0652: Ground everywhere: unloaded tiles answered coarse

Date: 2026-12-17. Status: accepted. Package WLD-19 (decision 0335). Focuses 3 (performance),
1 (modularity).

## Context

The ground seam (`GroundAccess`) answered only loaded tiles. With streamed ground a fluid
field read through the seam saw wall over every tile not loaded, so a sea existed only round
the anchor, and crowd rows far from the anchor (NAV-7) stood on the bare sphere.

## Options

1. Load far tiles in full (mesh, collider, body): memory and time grow with the world.
2. Coarse heights filled off the fixed step into a cache; a read finds `NO_GROUND` until
   they arrive, then the rectangle is listed as changed (the package's first plan).
3. Coarse heights worked out in the step on first read, as a pure function of the tile's
   file, its edits and the noise, and kept in a bounded cache.

## Decision

Option 3.

- **What answers.** A seam read whose cells are at least a tile's coarse step
  (`tile side / COARSE`, `COARSE = 16`) is answered from 16 x 16 coarse samples of the tile,
  bilinear between sample centres, loaded or not: a loaded tile gives its live heights at the
  sample points, which equal the samples a tile not loaded is answered from. Finer reads get
  the loaded tile's own heights, or `NO_GROUND` over a tile not loaded. Flat and round tiled
  ground alike.
- **Why loaded tiles answer coarse too.** At first loaded tiles answered as before. Then a
  tile loading round the anchor changed a 16 m cell's ground from the coarse value to the
  tile's point height, and a deep sea over it sloshed for minutes (water has little
  viscosity), keeping a chunk awake: the sea's coarse step cost about 11 ms every fourth tick.
  With one answer per cell size, streaming never moves a coarse reader (p99 0.16 ms), and a
  dig on a loaded tile still reaches it through the changed rectangle.
- **Where samples come from.** A tile with a file or edits: its full height grid at the
  sample points (the same code a load runs, with no mesh, collider or body). A plain noise
  tile: the noise at each sample point (`flat_noise_at`, `round::noise_at`), the same values a
  load would make there. Coarse within one height step of loaded at the coarse step (test).
- **Why not option 2.** The answer must not depend on when a background read finishes:
  with option 3 it is a pure function of saved state, so the hash is the same on any disk,
  thread count and after a restore, and nothing about the cache is saved. A tile file read
  in the step is what tile loading already does. Option 2 would also have made the first
  read of a sea answer wall and flood later.
- **Cache.** `TileSet.coarse`: a map of tile key to 256 heights (2 KB), at most
  `MAX_COARSE = 4,096` tiles (8 MiB), oldest out first; a loading or unloading tile drops its
  entry and its rectangle is listed as changed as before, so readers take the finer or
  coarser answer. A mutex only because seam reads take `&World`; reads are in-step, in order.
- **Readers.** Fluid fields read at their cell size, so a field of cells as coarse as the
  coarse step sees ground everywhere. Round nav (`NavGround` on `RoundWorld`) reads a point
  first and, where that finds no ground, the cell's own size centred in the cell.
- **Fluid step.** Found while measuring the sea, and kept because they cost nothing in
  results (hashes of every fluid scene unchanged): a dry cell sends nothing and a dry cell
  nothing flows into is left as it is, without the full per-cell pass (most cells of the
  chunks round a pond or stream are dry); the scan for types refused for want of a slot is
  skipped when a field has no more types than layers (a type takes one slot, so nothing can
  be refused). Fine water on a round world (PHY-18's scene) went from p99 8.7 ms to 5.8 ms,
  so its budget is back to 8 ms.

## Consequences

- A world-wide sea of 16 m cells (scene round-world-scale/sea, stability mode
  round-world-sea, budget 8 ms) holds water on every face with one anchor and sleeps once
  still: p99 0.16 ms on 4 cloud cores.
- Games with a terrain-read fluid field over streamed ground now get water past the loaded
  tiles; a field that relied on far tiles being wall should use `FluidBlock` or its own ground.
- Not done: colliders for unloaded ground.
