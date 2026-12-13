# 0444: 2D lights are an opt-in lit sprite pipeline under a `Darkness2d` resource

Date: 2026-12-13. Status: accepted. Package TWO-3.

## Context

A 2D game drawn with sprites and tile maps had no lighting at all: a dungeon, a night scene
or a torch was painted by hand into the images or faked with blended sprites. The 3D lights
(`PointLight`, decision 0380) shade models, not the sprite pass.

## Decision

- **`Darkness2d { ambient, top_layer, edge_light }`** (resource, core `light2d.rs`) turns
  2D lighting on. Without it the sprite pass draws exactly as before: extraction returns
  `light2d: None`, every run is plain and the lit pipeline is never made (test
  `without_darkness_lights_and_occluders_change_no_pixel`, and every reference image is
  unchanged). Sprites and tile batches on layers up to `top_layer` are lit; higher layers
  (a sign, a cursor) stay plain.
- **`Light2d { color, intensity, radius, falloff, shadows }`** (component) adds
  `color * intensity * (1 - d / radius) ^ falloff` in the XY plane. A pixel's colour is the
  image times `ambient + sum of lights`, in linear light, so lights add over the darkened
  layer. Shadows are decision 0445.
- **`SpriteNormal { image }`** (component): a normal map with the sprite image's layout
  (green up), so atlas frames and animation match. The light stands a quarter of its radius
  above the plane. A sprite without one shades flat: the shader gets a 1 x 1 stand-in
  without alpha. Normal maps are colour images to the loader, so a normal map PNG needs a
  `.import.json` sidecar with `"colour_space": "linear"` (decision 0551).
- **All presentation.** No system reads these; removing them before or after a run gives
  the same state hash (`lights_and_occluders_change_nothing_a_tick_computes`).
- **Drawing.** A second sprite pipeline (`renderer/sprite_light.rs`, `sprite_light.wgsl`),
  made on the first frame with `Darkness2d` so other scenes pay nothing at start-up. Runs of
  quads are keyed by image, normal map and lit or not (`spritebatch::RunKey`); without
  `Darkness2d` the keys hold only the image, as before. Lights live in storage buffers, not
  a uniform array, so shader compilers keep the light loop a loop (the Windows start-up
  lesson of REN-16). A pixel loops only over the lights of its cell in a grid of at most 32
  by 32 cells over the box round every light's circle, built on the CPU each frame. At most
  256 lights a frame, by entity id.

## Focuses

- Modularity: four small components in core; the renderer gains one pipeline in a new
  file and a key on its sprite runs. Tile maps join through a hook (decision 0445).
- Tokens: a light is five fields; a lit scene is one resource more.
- Performance: no cost without `Darkness2d`. With it, the CPU builds the grid and shadow
  rows (64 lights with shadows over a 64 x 36 hall: see the budget `LIGHTS_2D_64_MS`), and
  a pixel pays for the lights of its cell only.
- Graphics: lit wall faces, normal-mapped sprites and soft shadow edges in 2D.

## Alternatives

- Lighting into an off-screen light map, then multiplying: one more target per view and
  pass ordering in every view kind (stereo, camera views), for the same picture.
- Light per sprite on the CPU (vertex colours): no shadow edges inside a sprite or a tile
  batch, and every batch rebuilt as a light moves.
- Reusing `PointLight` in the sprite pass: its range and falloff are 3D metres with an
  inverse square; 2D games want a radius and a curve, and a 3D scene's lamps would light
  its sprites unasked.

## Consequences

- `examples/lantern-2d` (shadows) and `examples/lantern-2d-open` (no shadows) have
  reference images; `examples/lantern-2d-many` holds 64 lights for the budget and a render
  stability mode.
- Not mirrored: a flipped or turned sprite's normal map is read as if unturned.
