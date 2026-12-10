# World cells: a large world loaded by position

For a world too big to hold at once (open worlds, strategy maps, a town at a time). Optional:
a scene without `WorldCells` runs as before. Decisions 0377 and 0378.

1. Cut the world: build it as one scene, then `world_cells_bake` (`scene`, `out`, `cell_m`,
   `folder` default `cells`). Entities that refer to each other stay together; anything with
   a `StreamAnchor` or without a place stays in the main scene. Or write cell files yourself:
   `<folder>/<x>_<z>.cell.json`, ordinary scene files; cell (x, z) covers
   `x*cell_m <= X < (x+1)*cell_m` on X and the same on Z. A missing file is an empty cell.
2. The resource `WorldCells`: `folder`, `cell_m`, `bands` (ascending metres from the nearest
   anchor: band 0 is full detail), `lead` (ticks from asking to live), `per_tick` (most
   entities that arrive in one tick, e.g. 500). Physics in cells needs `PhysicsSettings` in
   the main scene.
3. `StreamAnchor { radius, keep }` on the player, a town or a camera rig, never on the
   presentation camera: cells within `radius` load, and leave beyond `radius + keep`.

What happens: a cell asked for at tick T is live at T + `lead` on every machine. Its entities
arrive switched off (`Inactive`, `CellArriving`: no bodies, no script turns), then switch on
together (`onEnable`). Members carry `InCell`; one that walks into another cell changes cell,
into an unloaded one it waits in that cell's store. A cell that changed while live is kept in
`WorldCellState` and comes back as it was left, ids included. Entities a game spawns belong to
no cell unless it adds `InCell`.

Scripts: `engine.cells.state(x, z)` ("unloaded", "arriving", "live"), `engine.cells.at(p)`
(`{x, z}`), `engine.cells.band(p)` (null without anchors). Events: `cell_live`,
`cell_left` (`stored` says whether it was kept), `cell_load_failed`. Rust modules ask the same
through core's cell hooks (`engine_core::cells`).

Check it: `world_cells_info` (`scene` or `session`, `ticks`, optional `x`, `z`): live and
arriving cells, live cells per band, members, kept cells and bytes, `most_in_a_tick`,
`over_budget_ticks` (a cell larger than `lead * per_tick` puts the rest in its go-live tick;
raise `lead` or bake smaller cells). Add a stability mode that walks an anchor across the
world (`sproutyard-test-game`).

Until background loading lands, a cell's file is read in the tick that asks for it: keep cell
files small.

## Far from the origin (worlds past about 8 km; decisions 0379, 0447)

Give each root entity `CellPosition { x, y, z }` (whole cells, cubes of `cell_m`): its
`Transform` is then the offset in that cell, exact anywhere. The engine moves it into the next
cell itself; children take the parent's cell. Physics runs one world per group of anchors
whose cells touch; bodies outside every anchor's `radius` sleep. Drawing, sound, hands and nav
are relative to the cell.
Scripts: `engine.cells.relative(a, b)` (vector a to b), `split(abs)` / `join(cell, offset)`,
`size()`. `observe_raycast` takes `cell`. `ViewScale { scale }` on a camera or headset rig
scales its near and far planes, hand reach, hearing and eye distance: a giant over a map.
