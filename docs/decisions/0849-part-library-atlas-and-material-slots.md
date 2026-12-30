# 0849: A part library carries one atlas and up to four material slots

Status: accepted (ANI-14, fifth part). Ends the "one material for every part" stand-in of
0834.

## Problem

Until now every part drew with the first material of the bake's model, so a body of wood, bone
and cloth parts showed a single colour. A material per part would cost one draw per part,
and the plan (0830) promised one multi-draw per level.

## Decision

- `anim_bake_parts` copies the material of every surface piece, part and worn part into one
  atlas per library (`atlas`: the side, a power of two up to 4096, default 1024; 0 bakes
  none). The atlas holds four images: colour (sRGB), surface (green roughness, blue metal, as
  glTF does), normal (only when a part has a normal map) and glow (only when a part gives
  off light). Material factors are multiplied into the texels, so every part draws with
  factors of 1.
- Each material gets one square cell, a power of two from 16 to 128 texels, sized by its
  largest texture (16 when it has none). The cell sits inside a square twice its side whose
  border repeats its edge texels. Cells pack in rows, largest first. While they do not fit,
  every cell halves. The renderer makes six mip levels, down to one texel per cell with its
  border, so no level mixes two materials.
- A part's texture coordinates (after its `KHR_texture_transform`) are moved into its cell,
  with 0 and 1 on the centres of the edge texels. A cell cannot repeat its texture, so a
  textured part whose coordinates leave 0 to 1 is refused, with its name. An untextured part's
  coordinates are clamped.
- Slots: the ways the materials draw (opaque, cut out at a given cutoff, see-through, both
  faces, unlit, glowing). Each distinct way is one slot, ordered opaque, then cut out, then
  see-through, so see-through parts draw last. There are at most four, and more are refused
  with the list of ways. One part is one mesh and draws in one slot; a part that mixes ways
  is refused. Each slot with parts in view adds one multi-draw per pass and level. Its glow
  is the largest emissive factor of its materials, and the glow image holds each texel's
  light divided by it.
- The file is `sproutyard.parts 2`: format 1 plus a look flag and, when set, the slots, one
  slot byte per mesh in the library's mesh order, and the images as PNG. Format 1 files
  still read, with no atlas, and draw as before.

## Consequences

For each library, the renderer makes one material group per slot and keeps one part uniform
per slot at its dynamic offset. Plain crowd draws are unchanged.

GPU memory at the default side, with six levels: about 5.3 MB per image. That is 10.7 MB
for colour and surface, and up to 21 MB with normals and glow. The file holds the images as
PNG.

`parts_of_different_materials_draw_from_one_atlas_as_whole_models_do` (GPU, lavapipe) bakes
a striped (textured) piece and a red piece. It draws them in one multi-draw, where the
painted whole model draws two, and they differ from that model in 0.14 % of pixels. A
glowing part adds one slot and exactly one draw, and lights the image.

The earlier part tests, which now carry texture coordinates and an atlas, stay within a
mean of 0.03 and have no pixel over the threshold.

A see-through slot draws in the crowd pass after the opaque slots, but its parts are not
sorted back to front.
