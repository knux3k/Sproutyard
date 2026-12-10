# 0482: Fluid over changing ground as built: seam reads, volume-to-level tables, blocks

Date: 2026-12-10. Status: accepted. Package PHY-10 (design: decision 0719; core: 0477;
two scales: 0481; ground seam: 0430).

## Context

Decision 0719 asked for fluid that follows the world's ground: a dug hole fills, raised
ground lifts the water, houses stand in a flood, and a pond smaller than a coarse cell keeps
its level instead of spreading over the whole cell. The ground comes from whatever module
fills the core ground seam (`engine_core::ground::GroundAccess`, terrain today), and the
fluid crate must not link that module.

## Decision

- **Ground from the seam.** `FluidGround::Ground { detail }` (1 to 8, dividing `cell_mm`):
  the field reads its ground through `GroundAccess::heights` at `detail` samples a cell
  side, in whole millimetres, when it is built and again each tick for the rectangles that
  `GroundAccess::changed` reports (only the cells they touch). A field asking for it in a
  scene with no ground module is refused (`fluid.ground`). `fluid_create` takes
  `ground_detail`. Samples off the ground make the cell a wall. Nothing about the ground is
  saved with the fluid: the ground module restores its own edits, and the field reads it
  again on load, so save, load and continue give the same bytes.
- **Volumes stay, levels move.** Regrounding never adds or removes fluid. A lowered cell's
  level drops and its neighbours flow in; a raised cell's level rises and flows out; ground
  raised out of the water leaves a dry island. The ledger holds exactly through it.
- **Volume-to-level tables.** A cell whose samples spread more than 2 cm keeps a table of
  `HYPS` = 8 heights, each the middle of an equal share of its area, lowest first
  (`Grid::hyp_of`, `Grid::hyps`); `ground[cell]` is the lowest. With a table, the level a
  volume fills to (`level_in`, integer) and its inverse (`depth_in`) replace ground plus
  depth: in the head of every layer (layers stack from the bottom in density order), in
  `surface_um`, in `fluid_edit` fill (`Grid::vol_to_reach`) and in the column bodies float
  in. A shadow cell under a fine tile ignores its table (its ground is the tile's level);
  its own ground and table come back when the tile closes. Flat cells keep no table and pay
  nothing.
- **Fine tiles.** A tile reads its interior ground through the seam at fine cell centres
  when it opens or loads, and again when a changed rectangle or block touches it (its grid
  is woken whole).
- **Blocks.** Component `FluidBlock { size }`: an axis-aligned box about the entity's
  translation (its turn is not used). Standing on the ground (its bottom at or below a
  sample) it raises that sample to its top, in every field, over any ground (flat, image or
  seam; flat and image fields keep their ground as made, at 4 samples a cell side, to give
  it back). A house smaller than a coarse cell so takes its share of the cell through the
  cell's table and the water fills the rest. Blocks are read each tick in scene id order in
  whole millimetres; when one appears, moves or goes, the cells under where it was and is
  are set again. A block held above the ground lets fluid flow under it. This replaces the
  design's "fixed colliders marked `FluidBlock`": a component of its own works without the
  physics module, and a house with a collider adds one with its size.

## Measured (cloud Linux, 4 cores)

`cargo test -p engine-fluid --test ground`: a 3 x 3 m hole 2 m deep dug across four 2 m
cells of a 32 x 32 m lake drops it by 17.58 mm (exact to 0.1 mm, hole level the lake's);
8 x 8 m raised 0.5 m under water lifts it 31.25 mm, then an island raised out of it lifts
it to 1.0689 m against 1.0688 m, volume exact; the same hole under a fine tile, far and
near within 0.1 mm; a house over 3 x 3 cells and a shed over parts of four stand dry in a
lake filled around them, and when the house is lifted away the lake drops to 0.4822 m
against 0.4823 m; a 4 x 4 m pit in one 8 m cell holds 8 m3 at 0.5000 m (a level spread over
the whole cell would sit at 0.875 m and the cell beside would stay dry either way).
`level_in` and `depth_in` invert within 8 um. Stability mode `fluid-terrain` (a script
sculpts a bank and a pit under tiles every second, a pit by a house at tick 60): tick p99
1.12 ms in a release build (budget 4 ms).

## Not done

The table has 8 shares, so a pond that is not a whole number of eighths of its cell is
off by up to one share's height (a 3 x 3 m pit in an 8 m cell holds 4.5 m3 at 0.56 m, not
0.5). Flow between cells still uses the depth spread over the whole cell, so water leaves a
cell with a table a little slower than the fine model. Fluid on unloaded terrain tiles
(WLD-9) reads as walls; it does not freeze with them yet. Blocks are axis-aligned boxes.
