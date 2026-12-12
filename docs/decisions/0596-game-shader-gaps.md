# 0596: Game shaders close their gaps through shader options and image layouts

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 1 (modularity, custom code),
3 (performance), 2 (tokens). Roadmap package REN-15.

## Context

A game that draws most of its world with its own shaders (decision 0181) met four gaps at
once: leaves cut with `discard` cast solid shadows; a shader read only 8-bit colour, never
numbers (heights, masks, ground stores of WLD-16); blended game-shaded draws were not sorted
between objects; and an image made in code had no smaller levels, so it shimmered far away.
Every part must be opt-in: a scene that uses none draws the same pixels at the same cost, and
no field may be added to a component (`ShaderMaterial` is in scenes and hashes).

## Options

1. A new component beside `ShaderMaterial` with flags for each part. Scene data, so a game
   repeats the same flags on every entity that uses a shader, and the flags are about the
   shader, not the entity.
2. Comment options in the shader source (`// @blend`, `// @no_fog` already work this way)
   for what belongs to the shader, and a layout stored with the image for what belongs to the
   image. Nothing in scenes changes; a shader says once how it reads its slots.
3. Do the parts always (sort every blended copy, cut every opaque game shader's shadow,
   bind every slot as numbers). Costs every game that does not need them: a fragment stage
   in every shadow map, one draw per blended copy, and no filtering of colour images.

## Decision

Option 2.

- `// @cut_shadows`: an opaque shader gets a second depth pipeline that runs the lit vertex
  stage and a fragment stage, `fs_shadow_cut` in `pbr.wgsl`, which builds the `Surface` from
  the tinted base colour, calls the game's `surface` and keeps the texel only if it was kept
  and its alpha is not under the material cutoff. It binds the lights group with 1x1
  stand-in shadow maps (a pass cannot read the map it draws), made the first frame that
  needs it. Such a shader also leaves the depth prepass, as cut-out materials do. Both faces
  cast. Rigid parts only: skinned game-shaded parts keep solid shadows.
- `// @sorted`: a blended shader's copies join the standard see-through draws, one draw per
  copy, sorted by squared distance from the first view's eye to the copy's origin; ties keep
  draw order (group, then instance), the same each frame. The package asked for the entity
  id as the tie: an instance carries no entity id, and draw order is as reproducible.
  Without the option nothing changes (one draw per group after the sorted draws).
- `// @texture texN data` and `// @texture texN layers`: per slot, an unfiltered binding
  (read with `textureLoad`, so 32-bit floats work on every GPU) and an array binding. The
  four slots' kinds make a key (`ShaderOptions::slot_bits`); group layouts are made per key
  on first use, key 0 being the layout every shader had. A shader rebuilt with other slots
  drops its material groups.
- `GameImages::set_layout(name, image, ImageLayout { format, layers, levels })`:
  `ImageFormat` `Rgba8` (sRGB colour, the default) or 16-bit or 32-bit floats with one, two
  or four channels; 1 to 256 layers; at most 256 MiB, each side at most 2048 (checked when
  stored). `set` keeps its meaning. Sprites, UI and world quads refuse anything but one
  layer of colour with a diagnostic, never a GPU validation error.
- `levels: true` makes the full chain on the GPU each time level 0 is written: a 2x2 mean
  by `textureLoad` per level and layer (`image_levels.rs`), so every format works, in its own
  submit after the upload. The shared game sampler gained linear filtering between levels;
  an image of one level reads exactly as before.

Measured on the software renderer (lavapipe, 1920x1080, 4x MSAA): 1,024 cut-out casters
cost 13 ms a frame more than the same casters cast solid (105 to 118 ms); making the levels
of a one-megapixel colour image costs about 7.5 ms each time it is written. Hardware numbers
are owner check OWN-1.

## Consequences

- Focus 1: a game reads its own data (heights, masks, ground stores) in its own shader
  without an engine change. Focus 2: four comment words and one call, listed in SHADERS.md.
  Focus 3: each part costs only where a shader or image asks. Focus 4: leaf shadows, far
  textures without shimmer, blended effects in order.
- Sorting by origin cannot order two objects that cross each other: the limit stays in
  SHADERS.md.
