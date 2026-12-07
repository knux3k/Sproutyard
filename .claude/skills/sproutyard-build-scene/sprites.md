# 2D sprites: clips, flip, sorting, nine-slice, pixel art

All optional components beside `Sprite` (decisions 0442, 0443). Leave them out and a sprite
draws as before.

- Atlas: `atlas_pack` packs PNG files (`images`, `out`) into one atlas PNG and a regions file
  beside it (`hero.png` gives `hero.atlas.json`), each region named by its file stem. Put
  the atlas in `Sprite.image`, then pick a region with `SpriteFrame` (`atlas`: the regions
  file relative to the scene, `name`), or give its rectangle to `SpriteRegion`.
- Animation: `SpriteAnim` holds `frames` (`x`, `y`, `width`, `height` in atlas pixels and
  `ticks` shown), `clips` (`name`, `from`, `count`), the playing `clip`, `start_tick`,
  `speed` (1 normal, 0 holds) and `looping`. An empty `clip` plays every frame. The frame
  follows game time, so pauses and saves hold it exactly; the engine writes `SpriteRegion`.
  A clip without looping holds its last frame and logs an event of kind sprite_anim_done (detail `clip`) on
  the tick it ends.
- From an editor's export: `sprite_sheet_import` reads the common sprite-sheet JSON (frame
  rectangles, `duration` in ms, `meta.frameTags` as clips, forward, reverse or pingpong)
  and sets `SpriteAnim` on `id` in `scene` or `session` (`clip`, `looping`, `start_tick`,
  `dt` optional). It answers `image`: the sheet's image for `Sprite.image`.
- Scripts: `self.playSprite("walk")`; options `speed`, `looping`, `restart`. The same clip
  keeps playing unless `restart`. Unknown clips throw.
- `SpriteFlip` (`x`, `y`) mirrors the image, for facing left and right with one set of frames.
- `SpriteAnchor` (`x`, `y`, fractions from the bottom left) is the point at the entity's
  position: `{0.5, 0}` puts the feet there.
- `SpriteSort` with `by_y`: top-down depth. Such sprites draw after the plain sprites and
  tile maps of their layer, the lowest on screen on top. Keep floors in a lower layer.
- `SpriteSlice` (`left`, `right`, `top`, `bottom` in image pixels, `pixels_per_unit`): the
  borders keep their size while the middle stretches to `Sprite.size` (panels, signs,
  frames).
- Resource `PixelArt` with `on`: nearest sampling for sprites and `UiImage`, exact atlas
  edges, each sprite moved onto whole pixels. Choose the orthographic `height` so one image
  pixel covers a whole number of screen pixels (the example: one unit per image pixel,
  `height` 45, so 4 screen pixels at 180 high and 6 at 270).

