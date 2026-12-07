# Water, lava, oil: fluid fields

Fluid that flows over the ground, fills holes, floods and keeps its volume is one entity
with a `FluidField`: a grid of columns in the XZ plane (decision 0719). It needs the engine
part `fluid` (on in the `sproutyard` tool; a game adds it to its engine features).

- Make one with `fluid_create`: `position` (corner of cell 0, 0), `cells` [x, z],
  `cell_mm` (500 is a good start; at most 4096 x 4096 cells), `layers` (types one cell holds
  at once, up to 4), ground flat (`height`) or from an image (`image`, `low`, `high`: red 0
  is `low` metres, 255 is `high`), `open` (fluid leaves at the edges), `every` (ticks per
  step: a big field steps less often).
- Types come from a `*.fluids.json` beside the scene: `{"format": 1, "types": [...]}`, each
  `name`, `density` (kg/m3; lighter types float on heavier ones), `viscosity` (0 to 1: flow
  lost per second), `rest_depth` (metres a film stops at), `color`. No file: one `water`.
- Fill with `fluid_add` (`volume` in m3 over an area), `fluid_fill_level` (up to a world
  height: a lake), take with `fluid_remove`. An area is `at` [x, z] with `radius`, or `rect`
  [x0, z0, x1, z1], or nothing for the whole field. A `session` is edited in place.
- Read with `fluid_sample` (ground, surface, depth per type, flow in m/s at points),
  `fluid_volume` (m3 per type in an area) and `fluid_summary` (wet cells, chunks awake and
  stepped, per type stored, added, removed, and `conserved`).
- Springs and drains: `FluidSource` (`field`, `kind`, `rate` m3/s, `radius`) and
  `FluidSink` (`kind` "" for every type, `rate` 0 for all of it) on entities with a
  `Transform`. Every change is counted in the resource `FluidLedger`.
- Scripts: `engine.fluidDepth(x, z)`, `engine.fluidSurface(x, z)`,
  `engine.fluidVolume(kind, x, z, radius)`, `engine.fluidAdd(kind, x, z, radius, m3)`,
  `engine.fluidRemove(kind, x, z, radius, m3?)`.
- Cost: still water sleeps in chunks of 32 x 32 cells and costs nothing; a moving
  256 x 256 field takes about 3 ms a tick on four cores. Keep fine fields small.
- Limits: a front onto a dry bed runs as a short wave a little slower than real water; the
  field is not drawn yet; bodies do not float yet.
- Errors: `fluid.field` (size, cell, layers), `fluid.types` (the types file, unknown keys
  refused), `fluid.ground` (the height image), `fluid.state` (saved chunk strings). At run
  time a broken field does not step and an event of kind fluid_error says why.
