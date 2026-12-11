# 0391: Decals: projected boxes read by the lit shader from the light grid

Date: 2026-12-10. Status: accepted. Focuses 4 (graphics), 3 (performance), 2 (context).
Roadmap package REN-7.

## Context

Games need marks on the world: bullet holes, scorch, paint, road lines, and a soft blob
shadow under a character where real shadows are off (gap G9). The renderer is forward with
clustered light lists (decision 0380): there is no G-buffer to project into after the fact,
and every lit pixel already finds its cell of a per-view grid of tiles and depth slices.

## Options

1. Deferred decals: draw each decal's box after the opaque pass and blend into the colour
   target. Needs base colour, normal and roughness stored per pixel to change them before
   lighting; the forward renderer has none, so a decal could only tint the lit result.
2. Mesh decals: cut the receiving geometry inside each box on the CPU and draw the pieces
   with a small depth offset. Exact, but costs CPU per decal and per receiving mesh, and a
   mark on a moving or skinned model needs cutting again every frame.
3. Forward clustered decals (as several forward engines do): the decal boxes are binned into
   the same grid as the lights; the lit shader walks its cell's decal list and changes the
   surface (base colour, normal, roughness) before lighting.

## Decision

Option 3.

- Component `Decal { image, size, depth, opacity, fade_seconds, start_tick }` on an entity:
  a box `size.x` by `depth` by `size.y` metres around the entity (scaled and turned by its
  transform), projected along the entity's local -Y. With no rotation a decal lands on the
  floor; turn it to face a wall. `image` changes base colour by its alpha. The optional
  component `DecalSurface { normal_image, roughness }` beside it bends the normal and
  replaces roughness (negative keeps the surface's), so the common mark needs six fields. Surfaces facing away from the projection, and ones seen
  edge-on to it, fade out, so a mark does not smear down the sides of a box.
- Binning: decals share the light grid's tiles and slices (decision 0380). The grid is built
  whenever there are decals, even when lights use the uniform path; its depth range covers
  lights and decals. Each cell has a second list (its own storage buffer) of decal indices,
  at most 64 per cell, filled newest first, so the oldest marks are the ones a full cell
  drops; the shader walks a list oldest to newest, so a newer mark lies on top. At most 4,096
  decals a frame; what does not fit is counted in `RenderStats::decal_overflow`.
- Images: one array texture of 256 by 256 layers with mip levels, at most 32 images (colour
  and normal images count alike), grown as images are first used. Each image is resampled
  to the layer size once on load. A colour layer is sRGB data decoded in the shader. What is
  past the cap, missing or a run-time `game:` image is not drawn and is reported once.
- Group 1 gains bindings 14 (decals), 15 (decal cell lists), 16 (the image array) and 17
  (a clamped sampler); the ray tracing variant binds them too.
- Off costs nothing: without decals no grid is built for them, nothing is uploaded and the
  lit shader skips the walk on one uniform flag (`FLAG_DECALS`) the same way for every pixel.

## Consequences

- Marks on everything the lit shader draws, moving and skinned models included, with no
  CPU cost per receiving mesh. The cost grows with decals per pixel: the per-cell cap bounds
  it.
- Decals change the surface before lighting, so lamps, shadows, reflections and fog treat
  them like paint. They land on whatever the lit shader draws; crowds, sprites, particles
  and UI have their own shaders and get none.
- Image size and count are fixed caps (256 px, 32 images); a game with more variety packs
  marks into fewer images later (an atlas region per decal would be a follow-up).
- Focuses: graphics (marks and blob shadows), performance (bounded walk per pixel, off is
  free), context (one component, plain fields).
