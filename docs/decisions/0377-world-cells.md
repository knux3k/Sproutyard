# 0377: World cells: loading a world by anchor positions, between ticks, switched off until live

Date: 2026-12-07. Status: accepted (package WLD-11). Focuses 1 (modularity), 2 (limited
context), 3 (performance).

## Context

A scene was all in memory. Terrain tiles, crowds, fluids and weather each need to know which
part of a large world is live, and must not each invent it (roadmap `modules.md`). Two
machines in lockstep must load the same cells in the same tick, so loading cannot follow the
camera or the disk. AST-8 (loading off the frame) is not on main.

## Options

1. A system inside the tick that sends `SceneAdd` requests: simple, but a whole cell arrives in
   one tick (no per-tick budget) and its entities run the moment they land.
2. A between-tick hook in core, run after scene composition, owned by an optional crate:
   it has the registry and modules in hand (as `SceneAdd` does), can spawn part of a cell per
   tick and settle modules for what it spawned.
3. Streaming by the presentation camera: what most engines do, but two machines would load
   different cells and hashes would part.

## Decision

Option 2. Core gains `cells.rs` with two hook resources and one call in `Sim::step` after
`compose`: `CellStreamer` (between-tick work) and `CellAccess` (is a cell live, which cell
holds a point, which detail band a point is in). The crate `engine-cells` (agent feature
`cells`, in the default build) fills them only for a scene with `WorldCells`; any other scene
gets neither and runs as before (drift hash unchanged).

- Cells are squares of `cell_m` on XZ; cell (x, z) is the added scene file
  `<folder>/<x>_<z>.cell.json` (a missing file is an empty cell). `.cell.json`, not
  `.scene.json`: a cell is not a scene to run alone, and 10,000 of them must not each need a
  stability mode.
- `StreamAnchor { radius, keep }` on simulation entities (a `Position`, else a `Transform`).
  Cells within `radius` are asked for; a loaded cell leaves beyond `radius + keep`. At most
  4,096 cells per anchor and 256 anchors, so memory is bounded by anchors.
- A cell asked for at tick T goes live at T + `lead`. Its file is read when it is asked for;
  if the reader says "not yet" the tick waits (`CellReader`, a hook AST-8 can fill), so the
  result never depends on disk speed. Ids for the file's entities are set aside when it is
  asked for. Entities arrive at most `per_tick` a tick across cells, in (x, z) order, carrying
  `Inactive` and `CellArriving` so no module builds anything for them; at T + `lead` the rest
  arrive and all are switched on together (scripts get `onEnable`). The first run of a world
  takes its start cells without a lead.
- Members carry `InCell`. Each run, member roots (no `ChildOf`) whose place is in another cell
  change cell in id order, or move with everything under them into that cell's store when it
  is not loaded. A reference between cells keeps working: stored entities keep their ids.
- Order in one run: crossings, unloads, cancels, asks, arrivals within the budget, go-lives.
- `WorldCellState` (saved and hashed) holds live cells with their signature, arriving cells
  with their progress, and the store (decision 0378). Events `cell_live`, `cell_left`,
  `cell_load_failed`. Operations `world_cells_info` and `world_cells_bake`; scripts
  `engine.cells.state`, `.at`, `.band`.

## Consequences

- One more call in `Sim::step`; a scene without `WorldCells` pays one missing-resource check.
- Cells load inside the tick that asks for them (file read and typing) until AST-8 lands; the
  status line names that part pending. The world-cells stability mode measures it.
- An entity crossing into an unloaded cell leaves the world until the cell loads. Entities a
  game spawns join no cell unless it gives them `InCell`.
- Physics is not built for arriving entities (they are off); it lets go of a leaving cell's
  bodies at its next step, as for any removal.
