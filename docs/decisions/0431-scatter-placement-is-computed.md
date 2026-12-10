# 0431: Scatter placement is computed from a jittered grid, per cell, never stored

Date: 2026-12-10. Status: accepted. Package WLD-4.

## Context

Outdoor scenes need tens of thousands of plants, stones and props. One entity per copy costs
scene size, tokens and tick time; a list of positions in the scene is as large and goes stale
when the ground is sculpted. The area rules ask for one component that describes a thousand
things and geometry that is a pure function of scene data and a seed.

## Decision

- **One component, `Scatter`, in a new optional crate `engine-scatter`** (cargo feature
  `scatter`, on in the CLI, off for games until they opt in). It names up to 16 items (a model
  or `mesh:scatter/grass`, a weight, a height, a sway and a collider radius) and the rules:
  an area of `size_x` by `size_z` metres centred on the entity's position (turn and scale of
  the `Transform` are ignored), `density` per square metre, `spacing`, world height and slope
  limits, a noise mask, random turn and scale, and a `seed`.
- **A jittered grid.** Candidates sit on a grid of side `g = max(1 / sqrt(density), spacing)`;
  each moves inside its own square by at most `g - spacing`, so two copies are never closer
  than `spacing` and every candidate is a pure function of `(seed, column, row)`. Density
  above `1 / spacing^2` is capped there. A candidate is kept when the surface is under it,
  within the height and slope limits and above `mask_cut` in the mask (`fbm2` gradient noise,
  three octaves, wavelength `mask_m`; 0 is no mask). The item, turn and scale come from more
  bits of the same integer hash. Maths is `+ - * /` and `libm` in f64, so the same seed and
  ground give the same placement bytes on every machine.
- **Surfaces.** `Ground` reads the ground seam (`GroundAccess::height_at`, decision 0430), so
  the crate does not link the terrain; `Colliders` casts a ray down onto scene colliders
  (game bodies and sensors skipped) from `reach` metres above the entity.
- **Cells.** Candidates are grouped into square cells of `cell_m` (rounded to whole grid
  steps), built independently, each holding its copies sorted by a random rank. Placement is
  rebuilt for a whole scatter when its component, position or on/off state changes, and per
  cell when the ground seam reports an edited rectangle under it. Built copies are a runtime
  cache (`ScatterWorld`), not state: they are rebuilt at load and after a restore. Limits: a
  million candidates and 65,536 cells per scatter (refused by the value rule).
- **Colliders** (optional, simulation state): an item with `collider_radius` above 0 gets a
  fixed cylinder per copy, its height the item's height times the copy's scale, as a game body
  keyed by scatter id, cell and copy (bit 61), at most 4,096 per scatter in cell order. The
  physics snapshot keeps them, as for terrain bodies.
- **`scatter_preview`** answers with counts, not positions: copies per item, candidates
  dropped by reason (no surface, height, slope, mask), colliders, and copies per block of
  cells (at most 256 blocks), from a scene file or a session.

## Consequences

- Modularity: an optional crate; it reads the ground through core, and draws through
  `BulkDrawHooks`. A scene without `Scatter` is unchanged: no resource, no system work beyond
  one query, no hash change.
- Tokens: a meadow is one component of about twenty numbers; the preview is about 1 KB.
- Performance: building costs one hash, one mask sample and one ground read per candidate;
  a tick with no change compares one component per scatter. See decision 0432 for drawing.
- Graphics: with the grass mesh and wind (decision 0432) the feature gives outdoor scenes
  their ground cover.
- The grid is visible as a faint regularity at low jitter (`spacing` close to `g`); a blue
  noise layout would hide it at the cost of cell independence. Not done.
