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
  (`tile side / COARSE`, `COARSE = 16`) over a tile that is not loaded is answered from 16 x 16
  coarse samples of that tile, bilinear between sample centres. Finer reads over such a tile
  still get `NO_GROUND`. Loaded tiles answer as before. Flat and round tiled ground alike.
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
- **Fluid step.** A coarse step skips the scan for types refused for want of a slot when the
  field has no more types than layers (a type takes one slot, so nothing can be refused); on
  a one-type sea that scan was most of a step. Same results, same hashes.

## Consequences

- A world-wide sea (scene round-world-scale/sea, stability mode round-world-sea) holds water
  on every face with one anchor. Its coarse step costs about 11 ms on 4 cloud cores every
  fourth tick, because a slow current by the loaded tiles keeps one chunk awake and a step
  takes two rings of chunks round an awake one: a follow-up for the fluid, not this package.
- Games with a terrain-read fluid field over streamed ground now get water past the loaded
  tiles; a field that relied on far tiles being wall should use `FluidBlock` or its own ground.
- Not done: colliders for unloaded ground.
