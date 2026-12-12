# Water, lava, oil: fluid fields

Fluid that flows, fills holes, floods and keeps its volume is one entity with a
`FluidField`: a grid of columns in the XZ plane. It needs the engine part `fluid` (on in
the `sproutyard` tool; a game adds it to its engine features).

- Make one with `fluid_create`: `position` (corner of cell 0, 0), `cells` [x, z],
  `cell_mm` (500 is a good start; at most 4096 x 4096 cells), `layers` (types one cell holds
  at once, up to 4), ground flat (`height`), from an image (`image`, `low`, `high`: red 0
  is `low` metres, 255 `high`) or from the terrain (`ground_detail` 1-8 samples a cell
  side: dug holes fill, raised ground lifts water, a pond smaller than a cell keeps its
  level), `open` (fluid leaves at the edges), `every` (ticks per step).
- `FluidBlock` (`size`) on a house or wall standing on the ground: fluid flows round it.
- Types come from a `*.fluids.json` beside the scene: `{"format": 1, "types": [...]}`, each
  `name`, `density` (kg/m3; lighter types float on heavier ones), `viscosity` (0 to 1: flow
  lost per second), `rest_depth` (metres a film stops at), `color`. No file: one `water`.
- Mixing: `"dissolves_in": ["water"]` makes a type (silt, a pollutant) join that carrier's
  layer where they meet and flow with it, its volume still exact (two such types per
  carrier). `"meet": {"water": "lava_cools"}` reports cells where both are as an event of
  kind fluid_meet (name, cell, x z) when the meeting begins.
- Change fluid with `fluid_edit`: `mode` `add` (`volume` m3 of `kind`), `remove` (up to
  `volume`, default all, of `kind`, default every type) or `fill` (to world height
  `level`), in `at` [x, z] with `radius`, `rect` [x0, z0, x1, z1] or the whole field.
- Read with `fluid_read`: wet cells, chunks, per type m3 stored, added, removed and
  `conserved`; m3 per type in an area (`kind` for one); `points` [x, z] give ground,
  surface, depth per type, flow m/s and dissolved shares; `meets`: cells where `meet`
  types are together now.
- Springs and drains: `FluidSource` (`field`, `kind`, `rate` m3/s, `radius`) and
  `FluidSink` (`kind` "" every type, `rate` 0 all) on entities with a `Transform`.
  `FluidLedger` counts every change.
- Scripts: `engine.fluidDepth(x, z)`, `fluidSurface(x, z)`, `fluidVolume(kind, x, z,
  radius)`, `fluidAdd(kind, x, z, radius, m3)`, `fluidRemove(kind, x, z, radius, m3?)`.
- Bodies: dynamic 3D bodies float, drift with the flow and raise the level (cells of 1 m
  or less); `FluidIgnore` `{}` opts one out. `FluidVolume` (`size`, `density`, `drag`,
  `flow`) is a still box of fluid, no field needed. `FluidSwim` (`swim_depth`) gets
  `depth` and `swimming` each tick.
- Two scales: a big coarse field (`every` 4) plus `FluidFine` on its entity (`ratio`,
  `tile_cells`, `radius`, `keep_ticks`, `tiles` []) opens fine tiles around entities with
  `FluidFocus` (`field`, `radius`): a player or dig site, not the camera. Edits, reads and
  bodies use the finest cells there; `fluid_read` lists `tiles`. 16 busy tiles: ~2 ms.
- Drawing: `FluidSurface` on the field's entity (`roughness`, `waves` 0 to 1, `fade_m`
  depth through which a type shows its colour's alpha, `min_depth_mm`, `chunks_per_tick`)
  draws see-through surfaces coloured by the top type, rippled along the flow.
- Gases: types with `"phase": "gas"` (`diffusion` m2/s; `settle` m/s downhill: a heavy
  gas) and `FluidAir` `{"gases": [], "chunks": []}` on the field: column totals the wind
  (the weather's, else `Wind`) carries. Same sources, sinks, edits and ledger; `points`
  list them after the layers in m3 per m2. That wind also pushes the top liquid layer:
  lakes tilt, slicks drift, windy lakes never sleep.
- Cost: still water sleeps; a moving 256 x 256 field takes about 3 ms a tick on four
  cores, its surface 0.5 ms more, two gases every 4 ticks 0.5 ms.
- Errors: `fluid.field`, `fluid.types`, `fluid.ground`, `fluid.state`. At run time a
  broken field does not step and an event of kind fluid_error says why.
