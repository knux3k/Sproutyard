# Grass, stones and props by the thousand: scatter

Ground cover is one entity with a `Scatter` (decision 0431), not one entity per plant. Needs
the `scatter` feature (on in the CLI and Studio; a game adds it).

- Add it with `entity_create`: `Transform` (only its position counts: the centre of the
  area) and `Scatter` with every field (`project_schema` `{"types": ["Scatter"]}`):
  - `items`: up to 16 of `{asset, weight, height_m, sway, collider_radius, color}`.
    `asset` is any model, or `mesh:scatter/grass` (a built-in 0.5 m tuft with two reduced
    levels). `color` white keeps the model's own look; another colour replaces it.
  - `surface`: "Ground" (a terrain, through the ground seam: copies follow sculpting) or
    "Colliders" (a ray down onto scene colliders from `reach` m above the entity).
  - `size_x`, `size_z` (metres), `density` (per m2), `spacing` (least distance), `seed`.
  - Limits: `min_height`, `max_height` (world metres), `max_slope_degrees`.
  - Mask: `mask_m` (patch size, 0 = none), `mask_cut` (-1 to 1; higher leaves more bare).
  - Look: `turn_degrees` (random turn), `scale_min`, `scale_max`.
  - Drawing: `cell_m` (cell side, 16 is good), `far_m` (not drawn past it, 0 = no limit),
    `thin_m` (from here a cell draws fewer copies, none at `far_m`).
- Several kinds at different densities (grass, shrubs, stones) are several scatters.
- Check with `scatter_preview` (`scene` or `session`, optional `entity`): grid points,
  copies per item, candidates dropped (no surface, height, slope, mask), colliders, copies
  per block of cells and a placement `hash`. Same seed and ground, same hash. Tune density
  and the mask with it before taking a screenshot.
- Wind: items with `sway` above 0 (grass 0.3 to 0.6) bend in the vertex stage while the
  scene has a `Wind` with `strength` above 0, gusts and all (decision 0432). No wind, or
  strength 0, draws exactly the still image. Sway is presentation: never in the state hash.
- Colliders: `collider_radius` above 0 gives each copy a fixed cylinder (radius and
  `height_m` times its scale), at most 4096 per scatter; needs `PhysicsSettings`. These
  are the only part that is simulation state.
- Cost: with one camera, cells outside its view are skipped whole. 106,000 tufts cost
  about 10 ms of render CPU for two eyes on a 4-core cloud machine, 8 ms with `thin_m` 45 and
  `far_m` 110 (a desktop is unmeasured). Set both for large areas and add `LevelOfDetail` so
  far tufts use their reduced levels.
- Limits: one million grid points and 65,536 cells per scatter (the value rule refuses
  more). Errors: `scatter.scatter`; at run time an event of kind scatter_error.
- Example in the engine repository: the scatter meadow scene (grass, shrubs, stones, wind).
