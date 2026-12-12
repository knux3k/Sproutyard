# 0581: Scatter as state: copies as rows that are taken, put, planted and grown

Date: 2026-12-11. Status: accepted. Package WLD-17 (scatter as state), on decisions 0431,
0432 (scatter), 0492 (crowd take and put), 0623 (save parts) and 0355 (slow systems).
Focuses 1 (modularity), 2 (tokens), 3 (performance).

## Context

A `Scatter` places up to a million copies from a seed; placement is computed, never stored,
so no copy can change. Games with large worlds need a tree felled, a rock lifted, a sapling
planted and a forest that grows, without an entity per tree and without paying anything
where nothing changed.

## Decision

- **A new component beside the scatter**, `ScatterState`: a stage table (per item and stage:
  model, size, height, collider, prefab), stage rules, a pass period, and, written by the
  module, one base64 text per changed scatter cell plus the next planted id. A scatter
  without it is built exactly as before (same placement hash, colliders and drawing); an
  untouched cell stores nothing.
- **Rows and ids**: a computed copy's id is its grid index `iz * nx + ix`; a planted copy gets
  the next id from 2^32. Per cell the module keeps three sorted lists: removed grid indexes
  (4 bytes), changed computed copies (16 bytes: id, stage, age, two `i32` the game owns) and
  added copies in whole numbers (millimetres from the entity, a turn in 65,536ths, a size in
  thousandths). A copy taken out and put back elsewhere keeps its id: its grid place is
  removed and the copy added. Whole numbers make a cell rebuilt after a load the same, bit
  for bit, as before the save.
- **Take and put** follow `crowd_take` (decision 0492): a taken copy becomes an entity with a
  `Transform`, a `Model` (or the stage's prefab) and a `ScatterPiece` that carries its row,
  item, stage, age and numbers; `scatter_put` makes it a row where it stands and removes the
  entity and its children; destroying the entity removes the copy for good.
- **Rebuilding**: a scatter with a state keeps each cell's computed placement (48 bytes a
  copy, only for such scatters), so an edit regroups one cell from it and the state without
  placing again (no ground queries), and colliders follow in the same call. Drawing groups
  runs by model (an item at a stage); without a state the models are the items, in order, so
  draws and collider keys are unchanged. With a state a collider's key holds the copy's place
  in the kept placement, which no take or stage change moves, and only the touched cell's
  keys are compared, so a take changes one body, not the cell's. When the 4,096-collider cap
  is reached, a change in a cell after the last one with a collider touches no body; a change
  before it compares the whole scatter, as the cap is counted in cell order. Stages that give
  and take colliders cost the physics world a body each (0.46 ms a tick when every row of
  100,489 flips each pass, budgeted apart).
- **The stage pass** does not use a slow system (decision 0355): a slow system has one period
  per module, and the period here belongs to each scatter. In game tick `t` it does cells
  `k * n / p .. (k + 1) * n / p` with `k = t mod p`: a function of the game tick alone, so no
  cursor is saved, a paused game does not grow, and every machine visits the same cells in the
  same tick, on one thread in cell and id order, whatever the thread count. A rule
  `{item, from, to, after}` ages a row at `from` once per pass and moves it after `after`
  passes; the age is kept beside the game's two numbers so it does not take one of them. A
  game that wants other growth calls `scatter_set_stage` from its own slow system.
- **Finding**: `scatter_find` names rows nearest a point across the ground (paged, at most 64)
  or the first copy along a ray, tested against an upright cylinder per copy (the collider's
  radius, else a fifth of its height) and cut short by anything solid the core ray hook hits
  first. The hands module is not changed (adding a field to `HandTarget` would change every
  hashed hand): a game passes a hand's ray (`HandState.ray_origin`, `ray_direction`) to
  `engine.scatterRay`, which answers through the same hook, and decides what a grab there
  means.
- **Seam**: `ScatterAccess` in core (take, put, plant, set stage, set numbers, count, row,
  near, ray), so scripts call it without depending on the scatter crate; operations
  `scatter_take`, `scatter_put`, `scatter_set_stage`, `scatter_find`, `scatter_count`.
- **Saves**: the texts are written into the component when the world is read as a scene
  (`BeforeExtract`, as fluids and ground stores do) and save parts `scatter_state` hold one
  cell each (`<entity>_<cell>`), so a save after changes in ten cells writes ten parts.

## Why not

- One entity per changed copy: thousands of grown saplings would cost thousands of entities
  and their hashes; rows cost 16 bytes.
- Positions as floats in the state: a float written as text and read back can differ in the
  last bit across paths; whole millimetres cannot.
- A slow-system cursor per scatter: it would be saved state for no gain over the tick rule.
- Growth by measured time: results would depend on the machine.

## Focuses

Modularity: everything is in the scatter crate behind its feature, with one core seam;
nothing changes for a scene without the component. Tokens: answers are counts or at most 64
short rows; the component's text is per changed cell. Performance: no cost without the
component; a stage pass that moves every one of 100,489 rows each period costs under 0.1 ms a
tick (0.04 ms measured), and a take with a put 0.06 ms on a cell of 1,024 copies (budget
`scatter_state_budgets`).
