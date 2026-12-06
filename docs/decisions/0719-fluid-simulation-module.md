# 0719: Fluids are an optional module of integer height-field columns at two scales

Status: accepted (design; built by packages PHY-5, PHY-7 to PHY-12 and WLD-10)

## Context

A game needs one fluid system that works over a whole world and at hand scale: rain fills
a lake, the lake overflows and floods a town, a hole a player digs fills with water. Other
games need no fluids and must pay nothing for them. The owner's requirements: optional and
free when off; deterministic inside the fixed step and in the state hash; volume conserved
except through explicit sources and sinks; fluid types as data (density, viscosity, colour,
how types mix or layer); two scales as one system with volume conserved across the seam;
flow over terrain that reacts to deformation; buoyancy, drag and displacement for bodies;
everything an operation, saved with the scene JSON, queryable by games; no game rules in
the module; a stated cost for headsets on Windows and Linux. Airborne quantities (a gas a
game can move and store) are a stretch goal.

Before this, PHY-5 planned only static box volumes, wind and blasts.

## Solvers compared

| Approach | World scale | Exact volume | Deterministic | Terrain | Bodies | Cost | Verdict |
| --- | --- | --- | --- | --- | --- | --- | --- |
| Height-field columns, virtual-pipe flow (one surface per column, flux per face kept between steps) | yes: cost per wet cell, still water sleeps | yes with integer volumes: every flux leaves one cell and enters another | yes in integers on every platform, any thread count | natural: ground is the column floor | buoyancy and displacement from column depth | about 15 to 60 ns per active cell and step | chosen |
| Full shallow-water equations (finite volume, Riemann solvers) | yes | yes in exact arithmetic | float, wet/dry fronts are fragile; fixed point is hard | natural | as above | 3 to 5 times the pipe model | better waves, not worth it for games |
| 3D grid (MAC, FLIP) | no: cubic memory and a pressure solve | drifts (level sets lose volume) | iterative float solves | needs voxel terrain | full | far over a headset budget at world size | no |
| Particles (SPH, position-based) | no: millions of particles for a lake | particle count is exact, density is not | neighbour search order and float sums | collision per particle | good | high, and saves are huge | no |
| Voxel cellular automaton | memory grows with volume | yes | yes | needs voxel terrain | weak | moderate | no momentum: floods creep instead of surge |
| Hybrid (columns plus local 3D particles) | yes | only if particles carry volume out of and back into columns | adds the particle problems | yes | better splashes | high | splashes are drawn, not simulated |

Not covered by columns: overhangs, caves under water, a true waterfall (drawn as a steep
surface), round worlds and 2D side views. A game that needs one of these gets a later
package; the column grid stays the base.

## Choice

**Crate and switch.** A new crate `crates/marionette-fluid` (depends on core, jobs and
postcard only) and an agent cargo feature `fluid` that is not in the default set. A build
without it has no fluid code. A build with it runs nothing for a scene without a
`FluidField`: the module inserts no resource and its systems return on an empty query, so
every pinned hash and reference image stays as it is. Names are brand-neutral (`Fluid*`,
`fluid_*`). Physics, terrain, weather and the renderer meet it only through core hook
resources of function pointers (the `TileAccess` pattern), so no crate learns another's
types.

**Units, all integer in the step.** Volume per layer per cell in cubic centimetres (`u64`).
Cell sizes in whole millimetres. Heads and depths in micrometres (`i64`): a depth is
`volume * 1_000_000 / cell_area_mm2`. Constants a step needs (gravity times step over cell
size, damping per type) are turned into fixed-point integers once at load from scene data.
The step uses only integer `+ - * /`, so results are the same bit for bit on every
platform, profile and thread count; the rare product that could overflow uses `i128`.

**Flow.** Virtual pipes: each cell keeps an outflow per face and layer. Per step the outflow
grows by the head difference times the constant, is damped by the type's viscosity, is zero
inside the type's rest band (`rest_depth`, which also makes lava stop in thick tongues),
and is cut so a cell never sends more than it holds (scaled down by integer division, floor).
A second pass moves the volumes: what a face sends is subtracted from one cell and added to
its neighbour, so the total cannot change. Both passes read only the previous state, so
they run on `Jobs` by chunk (32 x 32 cells) in any order. Field edges are walls, or open
edges that count as a sink.

**Sleep.** A chunk whose face outflows are all zero and whose cells and neighbours did not
change last step is skipped. Skipping it gives the same result as stepping it (that is the
test of the rule), so sleep is invisible to the hash. After a load every wet chunk is
stepped once. A still lake costs nothing.

**Layers and types.** A types file the field names (JSON, `"format": 1`), loaded at init and
reloaded on change, keyed by name: `density`, `viscosity`, `rest_depth`, `color`; PHY-8 adds
`dissolves_in` and `meet`; PHY-12 adds `phase: "gas"` with its own keys. A cell holds up to
four layers of immiscible types, ordered by density (ties by type order in the file). Each
layer flows on its own head: the top of the layer plus the layers above weighted by their
density over its own. A type that `dissolves_in` another becomes a dissolved amount of that
layer (up to two per layer), carried with the flow in proportion, floor, so each type's
volume stays exact. A `meet` rule only reports cells where two named types touch, as
bounded events; what that means (lava and water make stone) is the game's to do with the
operations. A fifth immiscible type that would enter a full cell does not flow there.

**Two scales.** One coarse grid over the world (default 8 m cells, stepped every 4 ticks)
and fine tiles (default ratio 16, so 0.5 m cells, 32 x 32 fine cells per tile) that exist
where a `FluidFocus` entity is near: a player character, a dig site, a camera rig the game
moves in the simulation. Never the render camera: what differs per machine stays out of the
simulation, so co-op lockstep holds. A coarse cell under a fine tile is owned by the tile.
Faces between fine tiles flow at fine resolution; faces between a tile and coarse cells are
computed at coarse resolution and the moved volume is shared out over the tile's edge cells
in whole cubic centimetres, with any part the coarse cell cannot supply refused, so the seam
conserves exactly. A tile that opens takes its coarse cell's volume and fills its fine cells
to a level (lowest ground first, integer search); a tile that closes adds its fine volumes
back. Activation keeps a hysteresis so a focus on a border does not flicker tiles.

**Sources and sinks** are the only way volume enters or leaves: `FluidSource` and
`FluidSink` components (point, rectangle or whole field, a rate per tick), the operations
`fluid_add`, `fluid_remove` and `fluid_fill_level`, and open edges. A `FluidLedger` resource
(present only with a field) holds per type what was added, removed and is stored; tests
check `stored == added - removed` every tick. Rain, evaporation, soaking into soil and
storage in a tank are a game calling these.

**Terrain.** The field's ground is flat, a height image, or the terrain ground seam: a core
hook that terrain (WLD-3, and the streamed terrain tiles planned beside it) fills with
rectangle reads of integer millimetre heights at a chosen cell size, a version and this
tick's changed rectangles, and tile load and unload events. Fluid stores volume above the
ground, so ground raised under water lifts the surface and a dug hole fills from its
neighbours. Coarse cells keep a short volume-to-level table built from fine heights, so a
pond smaller than a coarse cell holds its true level. Fluid on an unloaded terrain tile
freezes with it. Fluid never writes terrain. Fixed colliders marked `FluidBlock` (walls,
houses) are raised ground in the cells they cover.

**Bodies.** Dynamic bodies in a field are coupled unless marked `FluidIgnore`: buoyancy from
the submerged part of the collider (sampled at up to eight points), drag against the local
flow, and, in cells of a metre or less, displacement: the submerged volume per cell adds to
the head, so a dropped crate raises the water around it and makes a wave while the fluid
volume stays exact. Forces go through a per-step force accumulator in physics, never inside
the solver. A static `FluidVolume` box (no simulation) gives the same buoyancy and drag to
games that only need a pool.

**Gases (stretch, PHY-12).** The same module carries airborne quantities as a second channel
on the same grid: per cell the column total of up to four gas types, moved by the wind
(upwind transfer, integer) and by diffusion, optionally settling toward low ground for a
heavy gas. Same sources, sinks, ledger, saving and queries, so a game can move and store a
greenhouse gas. It is not an atmosphere model: no pressure, temperature or vertical layers.
That would be a separate system if a game ever needs it.

**Saving and the hash.** Field state is scene data: the `FluidField` component holds the
grid as per-chunk strings (`"f1:"` and base64 of a canonical encoding of volumes, face
outflows and dissolved amounts; dry chunks absent). Only chunks that changed in a step are
encoded again, so the cost follows the active cells. The same state always gives the same
bytes, the state hash covers it with no special case, and `session_save` writes it like any
other component. Fine tiles keep their state in a `FluidFine` component and gases in a
`FluidAir` component on the field's entity, added by their packages, so no package adds a
field to a component another one shipped. About 3 bytes per wet cell: a 250,000-cell flood
is about 1 MB of scene text.

**Operations and queries.** `fluid_create`, `fluid_add`, `fluid_remove`, `fluid_fill_level`,
`fluid_sample` (up to 64 points: ground, surface, depth per layer, flow velocity, dissolved
amounts), `fluid_volume` (per type in a rectangle or circle, exact and in cubic metres),
`fluid_summary` (size, wet cells, awake chunks, ledger, fine tiles, last step cost), and
later `fluid_meets`. Answers stay under 2 KB. Scripts get `engine.fluid` calls through a
core hook; Rust gets plain functions in the crate.

**Drawing (WLD-10).** A surface mesh per chunk from the column tops, fine tiles drawn instead
of the coarse cells beneath with skirts at the seam, colour and alpha of the top layer's
type tinted by dissolved amounts, a flow attribute for moving normals, eased between ticks
for smooth frames. Only chunks that changed upload new vertices. WLD-5's water shading
applies to these surfaces when the scene has it. Splashes and spray are drawn effects and
carry no volume.

## Cost for headsets (estimates; each package measures and pins a budget)

The tick is 60 Hz and a 90 Hz headset frame is 11.1 ms, so the fluid share is set at 1.5 ms
per tick on four cores at the reference size, and near zero at rest.

| Part | Reference size | Estimate per tick, 4 cores | Scales with |
| --- | --- | --- | --- |
| Coarse step | 1024 x 1024 cells of 8 m (8 km), a quarter awake, every 4 ticks | 0.5 to 0.9 ms | awake cells x layers / step interval |
| Fine tiles | 16 tiles of 32 x 32 at 0.5 m, every tick | 0.1 to 0.3 ms | awake fine cells x layers |
| Bodies | 200 coupled bodies | under 0.1 ms | bodies x sample points |
| Gases | the coarse grid, two gases, every 4 ticks | 0.2 to 0.4 ms | awake cells x gases |
| Encoding for the hash and saves | changed chunks only | under 0.1 ms | changed cells |
| Drawing (GPU, both eyes) | 4 km visible coarse with distance detail, plus fine tiles | 0.3 to 0.6 ms before water shading | visible chunks; vertex upload under 1 MB per tick |

A flood through a whole lowland is the worst case; when it exceeds the share, the coarse
interval grows (a field setting), not the frame.

## Consequences

- PHY-5 becomes the fluid core; wind and blasts move to PHY-7; new packages PHY-8 to PHY-12
  and WLD-10. WLD-5 takes buoyancy from PHY-11 and can shade WLD-10's surfaces.
- Terrain must provide the ground seam above (recorded with WLD-3 by the plan thread for
  optional modules).
- Focuses: modularity (own crate, off by default, hooks instead of dependencies);
  tokens (bounded answers, summaries before samples, a short types file); performance
  (integer, sleeping chunks, jobs, measured budgets); graphics (WLD-10 and WLD-5).
