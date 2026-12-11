# 0579: Ground stores live in the ground's tiles, saved as one string per store and tile

Date: 2026-12-11. Status: accepted. Package WLD-16 (ground stores), on decisions 0375, 0376,
0428 and 0430. Focuses 1 (modularity), 2 (tokens), 3 (performance).

## Context

A game wants an amount per place: ore under a field, water in the soil, snow depth. Before
this package it kept a grid of its own, which was not streamed with the terrain's tiles, not
saved in parts and not seen through the ground seam. The amounts must stream, hash and save
with the tiles, cost nothing in a scene without them, and stay exact integers.

## Decision

- **`GroundStores` on the ground's entity**, beside `Terrain` or `TerrainTiles`: `stores`
  (up to eight definitions), and two lists the module writes: `tiles` (the amounts of each
  tile that differ from the store's start, one string per store) and `ledgers` (per store:
  `total`, `given`, `taken`). A plain `Terrain` counts as one tile, `(0, 0)`.
- **A store** has a `name`, the game's `unit` (text the engine never reads), a `cell_mm`
  that is a whole multiple of the terrain's cell (8,000 by default) and divides a tile's
  side, a `cap` per cell, `spread` (decision 0580), `cm3_per_unit` (0: not exchanged with
  fluids), `thresholds` that raise events, and a `start` recipe.
- **Cells are `u16` when the cap is at most 65,535, else `u32`**, so the usual store costs
  two bytes a cell (a tile of 128 by 128 cells: 32 KB) and a large count is still exact.
  In memory the module keeps one array per loaded tile and store (`stores.rs`, resource
  `StoreWorld`); arrays of an unloaded tile are dropped.
- **Text only when read.** A changed tile is marked; its strings are written when the world
  is read as a scene (`BeforeExtract`, as fluids do) and when the tile unloads. A string is
  `<store>:<base64>` of LEB128 pairs (cells skipped, zigzag difference from the start), the
  terrain edit format of decision 0428, so the same amounts give the same bytes and the
  state hash needs no special case. An unloaded and reloaded tile decodes the same string:
  same amounts, same hash.
- **Save parts** `ground_stores`, key `<entity>_<x>_<z>`: a tile's strings are one part, so
  ten changed tiles write ten parts and an unchanged tile writes none.
- **The start recipe** is worked out per tile when the tile is first made: layered noise at
  the cell's world centre scaled to `amount`, kept only where the ground's height, slope and
  a layer's weight pass the recipe's mask, read from the tile's own grid. It is a pure
  function of the place, so tiles are made alone and in any order with the same bytes.
- **Reads** go through a new core seam, `engine_core::ground::GroundStoreAccess`, so
  scripts and other modules read and change stores without depending on the terrain crate.

## Why not

- A separate store grid per entity (not in the tiles): it would not stream or save in parts,
  which is the reason for the package.
- Writing the strings after every edit (as terrain heights are): a spreading store changes
  thousands of cells a tick; encoding only when a scene is read costs nothing per tick.
- `u32` cells for every store: twice the memory for the usual small counts.
