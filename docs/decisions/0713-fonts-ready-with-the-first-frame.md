# 0713: Fonts a scene names load with its first frame

Status: accepted

## Context

Fonts load lazily (decision 0521): the first text drawn in a face reads and parses the font
file and bakes its first block of glyphs into the atlas, inside that frame's recording.
Measured in release, that is about 8 ms for the face and 10 ms for the block, per font. A game
whose bold face first shows on a panel in play drops a frame every session, the same way a
pipeline made in play does (decision 0412), and nothing counted it.

## Choice

- Resource `UiFontsReady { fonts: Vec<String> }` (names as `UiTextStyle::font`, commas
  allowed). The renderer's `prepare` loads each font, bakes its Basic Latin block, and loads
  `builtin:sans` (the end of every chain). The `UiFontDefault` font is always made ready. Asking
  again costs a lookup, so this runs every frame and also covers a font added later.
- `Fonts::ready` and `Fonts::loads` in the assets crate; `FrameData::fonts_ready`.
- `Renderer::late_fonts` (and `Offscreen::late_fonts`) counts font loads and glyph-block bakes
  after the first frame that no `UiFontsReady` asked for, next to `late_pipelines`, in the
  window's frame numbers and the headset report.
- Baking stays per block: a block baked ahead covers every later text in those letters.

## Consequences

A scene lists the fonts its text can use and its first frame pays for them while it is
already a loading frame. Letters outside Basic Latin still bake on first use, and count as late.
