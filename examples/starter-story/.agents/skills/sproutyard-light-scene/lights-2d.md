# 2D lights and shadows (sprites and tile maps)

Opt-in and drawn only (decisions 0444, 0445): no system reads them, replays and hashes do
not change. Without the resource `Darkness2d` the sprite pass draws as before.

- Resource `Darkness2d`: `ambient` (RGB light every lit sprite gets; `{0.03, 0.03, 0.05}` is
  a dark dungeon, `{1, 1, 1}` the plain look), `top_layer` (sprites and tile layers above
  this layer stay plain: signs, cursors), `edge_light` (world units light enters a wall past
  its edge, so lit wall faces show; 0.3 for one-unit cells, 0 keeps walls dark).
- `Light2d` on an entity: `color`, `intensity`, `radius` (world units, nothing beyond),
  `falloff` (1 straight fade, 2 softer), `shadows`. Put it on a lantern sprite's entity to
  carry the light with it. Up to 256 lights a frame; a pixel pays only for lights near it.
- Shadows: solid tile map cells cast them by themselves (one-way cells do not). Props use
  `Occluder2d`: `points` in the entity's local XY (2 to 64), `closed` joins the last to the
  first; a crate of size 1 is the four corners at plus or minus 0.5.
- `SpriteNormal` (`image`): a normal map laid out like the sprite's image (green up), so
  lights shade its relief. Give the PNG a sidecar `<file>.import.json` with
  `{"colour_space": "linear"}`, or the shading comes out wrong.
- Light adds in linear light: an ambient of 0.1 already looks like a third of full
  brightness on screen.
