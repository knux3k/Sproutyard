# Decals: marks on the world

Bullet holes, scorch, paint, road lines, and a soft blob shadow under a character where
real shadows are off (REN-7, decisions 0391 and 0392). A decal is a box projected onto
the surfaces inside it; it changes their colour (and optionally normal and roughness)
before lighting, so lamps, shadows and fog treat it like paint.

| Component | Fields | Use |
| --- | --- | --- |
| `Decal` | `image` (PNG or `builtin:`), `size` {x, y} metres, `depth` metres, `opacity` 0 to 1, `fade_seconds` (0 keeps it), `start_tick` | the mark |
| `DecalSurface` | `normal_image` (tangent-space normal map, "" none), `roughness` (0 to 1, -1 keeps the surface's) | beside `Decal`: dents, wet or glossy paint |
| `RefuseDecals` | none (`{}`) | no decal lands on this entity's models |

- The box is `size.x` by `depth` by `size.y` around the entity, scaled and turned by its
  `Transform`, and projects along the entity's local -Y. Unturned it lands on the floor.
  For a wall facing +Z turn it 90 degrees about X: rotation `{"x": 0.7071068, "y": 0,
  "z": 0, "w": 0.7071068}`; the image's top then points up.
- Put the box's centre on the surface and keep `depth` small (0.2 to 0.5) on walls, so the
  mark does not reach objects in front. Surfaces facing away or edge-on fade out.
- The image's colour replaces the surface's by its alpha: draw marks on a transparent
  background. A blob shadow is a black soft circle; make its box tall enough to reach the
  ground from the character and give the character `RefuseDecals`.
- Fading: `fade_seconds` 20 and `start_tick` `engine.tick` when a script spawns it. It
  holds most of its strength, then goes, by game time (a paused game holds it). A faded
  decal draws nothing but its entity stays: give it `DestroyAt { tick }` for the tick its
  fade ends (or call `engine.destroy` then).
- Newer marks (higher entity id) lie on top of older ones.

Limits: 32 different images (colour and normal maps alike), each resampled to 256 by 256;
4,096 decals a frame; 64 in one small area of the screen, where the oldest are dropped.
`observe_stats` reports `decals` (drawn) and `decal_overflow` (dropped). An image that is
missing or past the 32 is reported as `render.asset` and its decals are not drawn.

Cost: each pixel walks the decals whose boxes reach its screen area, so many large boxes
over the same pixels cost most. Without any decal nothing is spent.
