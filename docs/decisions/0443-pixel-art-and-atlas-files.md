# 0443: Pixel art as one resource; atlases as a PNG plus a regions file

Date: 2026-12-06. Status: accepted. Package TWO-2.

## Context

The sprite sampler was always linear, so pixel art drew blurred, and atlas regions were
inset by half a texel against bleeding, which shifts texels under nearest sampling. Atlases
had to be made outside the engine and their rectangles copied by hand.

## Decision

- Resource `PixelArt { on }` (presentation only, read at extraction into
  `FrameData::pixel_art`). Every sprite texture already loaded keeps a second bind group
  with the nearest sampler (`GpuTexture::nearest`, made when the texture is), so turning it
  on or off needs no reload: the sprite pass and screen UI images pick the group per frame.
- Under it, a sprite's region uses its exact edges, and the whole sprite is moved (less
  than half a pixel each way) so its bottom-left corner lands on a pixel corner of the first
  view (projected, rounded, unprojected on the CPU in `spritebatch::look_quads`). At a
  whole-number scale every screen pixel then shows exactly one texel. The view-projection
  and target size of the first view travel to the sprite builder as `spritebatch::Snap`; a
  frame's other views share the same vertices.
- Operation `atlas_pack`: PNG files in, one atlas PNG and `<name>.atlas.json` out
  (`AtlasFile { image, width, height, regions }`, regions by file stem in a sorted map).
  Shelf packing, tallest first, ties by input order; the atlas is the smallest power-of-two
  width that fits, height trimmed. No new dependency: the PNG codec the engine already has.
  Same files, same bytes.
- `SpriteFrame { atlas, name }` names a region; the system `sprite::resolve_frames` reads the
  file when the component changes (bounded cache of 64 files in the system's own state,
  never in the world) and writes `SpriteRegion`. Failures log `sprite_frame_failed` with
  `sprite.atlas` or `sprite.no_region`.
- Operation `sprite_sheet_import` reads the common sprite-sheet JSON export (a `frames`
  array or object with `frame {x, y, w, h}` and `duration` in ms; `meta.frameTags` with
  forward, reverse and pingpong) into `SpriteAnim`. Object keys are ordered by name with
  numbers by value (JSON objects carry no order here). A reverse or pingpong tag is a run of
  copied frames at the end, since a clip is a run. With `id` it writes through
  `component_set`; without, it answers the value when under 1.5 KB.

## Alternatives

- A nearest sampler chosen per image by file name or flag: game images already have
  `nearest`, but an art style is a game-wide choice and one resource keeps it one line.
- Snapping in the shader: needs the target size in the shared view uniform, which every
  pass reads; the CPU move costs a few multiplies per sprite only under `PixelArt`.
- `SpriteFrame` resolved at draw time: the renderer would read game files during a frame;
  resolving on change keeps the region in the scene state like any other.

## Consequences

- Focus 2: a crisp pixel-art game is one resource; an atlas is one call. Focus 3: one extra
  bind group per sprite image; nothing per frame without `PixelArt`. Focus 4: exact texels.
- Screen UI image positions are not moved onto whole pixels (they are laid out in pixels
  already); only their sampling changes.
