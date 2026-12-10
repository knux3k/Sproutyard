# 0379: Exact positions far from the origin: whole cells plus an offset

Date: 2026-12-10. Status: accepted. Package WLD-12 (cells: WLD-11, decisions 0377 and 0378; view
scale and round worlds: 0447). Focuses 1 (modularity), 3 (performance), 4 (graphics).

## Context

`Transform` holds `f32` metres. 1,000 km from the origin one `f32` step is 6 cm, so physics
jitters, characters stutter and drawing shakes long before a world of many cities ends. The
world cells module (WLD-11) already cuts the world into square cells of `cell_m` metres
around anchors. The package asked for exact places far out without changing what
`Transform` is, zero cost for scenes that do not use it, and one compare per moving entity
per tick for scenes that do.

## Decision

- **A place is a cell plus an offset.** `CellPosition { x, y, z }` (whole `i32` cells, in
  `engine_core::frame`) is opt in. With it, an entity's `Transform` (of a root; children
  inherit the parent's cell) is the offset from its cell's corner. `Transform` itself is
  unchanged. Cells are cubes of `WorldCells.cell_m`; a `CellPosition` without `WorldCells`
  is refused (`cells.position_without_cells`).
- **Exact moves between cells.** System `rehome` (after physics, before effects) checks each
  root's offset against a band `[-cell_m/2, 1.5 cell_m)` per axis: one compare when nothing
  crosses. Past the band the entity moves one cell and the offset loses exactly `cell_m`
  (Sterbenz: `a - b` is exact for `b/2 <= a <= 2b`), so a walk across borders keeps every
  bit. The band's slack stops an entity on a border from flipping every tick. A jump of
  more than one cell is done in `f64`. `Position` (the 2D place) moves with it.
- **One physics world per group of cells.** While a world has a `CellFrame` (WorldCells and
  at least one `CellPosition`; without one nothing below runs and old scenes, the WLD-11
  example among them, keep their hashes), each stream anchor makes a box of cells live;
  boxes that touch are one group; each group has its own Rapier world whose origin is a
  whole cell near its first anchor, kept while that anchor stays within 4 cells. Bodies are
  put into the group frame before the step and back after it; per body the exact `f64`
  place written back and the frame value it came from are kept, so a body at rest is not
  moved (and woken) by rounding. The lowest anchor's group is the `Physics` resource, so
  every reader of it works unchanged. Bodies in no group sleep: no physics body, their
  `Transform` and velocities kept. Groups and that memory are saved in snapshots (appended;
  old snapshots load).
- **One helper for other systems.** `engine_core::frame` gives `CellPoint` (cell + offset;
  `absolute` in `f64`, `minus` in `f64` to an `f32` vector), `relative(world, a, b)` and
  `raycast(world, from, dir, max, filter)` (the physics module offers the grouped cast as
  `CellRayCaster`; the nearest group's world answers). Hands, `observe_raycast` (new
  optional `cell`), sound (positions relative to the listener's cell), navigation (agents
  in the frame of their surface's cell) and scripts (`engine.cells.size/relative/split/
  join`) use it. No new operations; operations that place things already take the
  `CellPosition` component.
- **Drawing relative to the view's cell.** Extraction shifts every placement by the cell of
  the view (the lowest-id camera that is on): the GPU only sees small numbers. Blending
  between ticks is done inside the entity's own cell first, then shifted, so a cell change
  between two ticks is not a 20 m (or 1 km) jump. Bulk and quad hooks get the eye in their
  own frame and their output is shifted. Placement records keep the cell.
- **Depth from 5 cm to 1,000 km: two ranges.** Reversed depth would need renderer changes
  in every pass and in shadows. Two ranges use what exists (camera views, decision 0413): a
  far camera (near plane in the hundreds of metres) draws first, a near camera (5 cm to a
  few km) clears depth with alpha 0 and draws over it. `ViewScale` multiplies both planes
  of a camera, so one camera at scale 10,000 sees a continent with the same depth
  precision as a room. The renderer is unchanged.

## Consequences

- Zero cost off: no `CellPosition` component id, no `CellFrame`, every new path returns at
  its first check; the drift hash and every pinned hash are unchanged.
- A drop 5,000 km out rests bit for bit as at the origin; a walker crossing four borders
  5,000 km out matches the same walk near the origin bit for bit and the walk without cells
  to 0.1 mm (test `far_origin`). Later Rapier meets the contacts of a ground slab that
  joins the group in another order than in one world, so walks diverge by millimetres
  after that: two runs of the same scene still match exactly.
- Not yet shifted: crowds (NAV-5 arrays), sprite hooks and height fog read plain
  translations. Nav obstacles are taken in the surface's cell. Carrying a body across
  groups' borders and the two-range composite have no test yet.
