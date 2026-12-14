# 0682: Shaped text for joined, right-to-left and unspaced scripts

Date: 2026-12-14. Status: accepted (package L10N-2). Focuses 1 (modularity), 2 (agent use),
3 (performance), 4 (graphics).

## Context

UI-1 laid text out a character at a time, left to right, in glyphs baked 128 code points at
a time into one distance-field atlas of at most 2 MB. That draws Latin, Greek and Cyrillic.
Arabic letters change shape with their neighbours and run right to left; Hebrew runs right to
left; Chinese and Japanese have no spaces to break lines at and thousands of characters, far
more than the atlas holds at 48 pixels per em. L10N-1 made the language a player setting;
this package makes those languages draw.

## Decision

- **Two paths.** `Fonts::layout` sends a text to the new path (`text_shape.rs`) only when it
  has a character at or past U+0590 outside the blocks of Latin, Greek and Cyrillic
  extensions, punctuation and symbols, or a bidirectional control. Every other text is laid
  out by the old code, unchanged, so every pinned image and layout stays as it was.
- **Shaping.** Per paragraph: the bidirectional algorithm (UAX #9, crate `unicode-bidi`)
  gives levels; the text is cut into runs of one level, one font of the chain and one script
  (marks, joiners and neutral characters stay in the run before them when its font has
  them); each run is shaped by `rustybuzz` 0.20, HarfBuzz's shaping in safe Rust, on the
  same `ttf-parser` the module already used. Lines break where UAX #14 allows
  (`unicode-linebreak`), measured in logical order, or inside a word wider than the line at a
  cluster's start; each line is then reordered (UAX #9 L2) and placed.
- **Alignment.** On this path `Left` and `Right` mean the start and the end of the
  paragraph's direction, so an Arabic text in a node aligned `Left` starts at the right edge.
  Text on the old path is always left to right, so nothing there changes.
- **Glyphs by id, inside the same bound.** Shaped glyphs are baked one at a time by font and
  glyph id; those of Han, kana, Hangul, Bopomofo and Yi at 32 pixels per em instead of 48,
  with the spread scaled so the field is the same in em (outlines and shadows keep their
  width). `Fonts::frame`, which the renderer calls before each frame's text, repacks an atlas
  that is past half its largest height (or that failed a bake) when it holds shaped glyphs
  the last frame did not draw: a new atlas gets the box, every block-baked glyph and the
  glyphs drawn last frame, copied, not baked again. So a language with thousands of
  characters stays inside 2 MB for any amount of text over time; a single frame that needs
  more than fits leaves the rest out (`TextLayout::unbaked`, not the box) and draws them in
  the next frames.
- **A cache.** A shaped layout is kept by text, fonts and parameters (512 at most, cleared on
  a repack), so a text that stays on screen is shaped once.
- **Mirrored screen UI.** `Translations` gets `mirror`, set for a language written right to
  left (`strings::right_to_left`: Arabic, Hebrew, Persian, Urdu, Pashto, Sindhi, Uyghur,
  Yiddish, Dhivehi, Central Kurdish, Syriac) unless `marionette.json` says
  `"strings": {"mirror": false}`. The renderer's extraction and the window's button hit test
  mirror every screen node and clip (`UiNode::mirrored`: the anchor on the other side, the x
  offset turned); nodes that follow a world point stay on it. Like the rest of
  `Translations` it is presentation: no system reads it, the hash does not change.
- **Dependencies** (the rule of decision 0648): `rustybuzz` (MIT; its only `unsafe` is
  `Pod` impls of plain structs, and a wasm shaper behind a feature left off), `unicode-bidi`
  (MIT or Apache-2.0; one `unsafe` UTF-8 conversion), `unicode-linebreak` (Apache-2.0),
  `unicode-script` (MIT or Apache-2.0). All are behind the new `engine-assets` feature
  `scripts` (on by default); without it such text takes the old path.

## Rejected

- Shaping every text: Inter's contextual forms and HarfBuzz's kerning would move Latin text
  by a pixel here and there and change every reference image, for no gain in those scripts.
- `harfrust`, HarfBuzz's newer Rust port: it brings the `read-fonts` stack, a second font
  parser beside `ttf-parser` and `fontdue`, for the same shaping.
- `icu_segmenter` for line breaks: dictionaries for Thai and Lao, but a much larger
  dependency. UAX #14 alone breaks Chinese and Japanese correctly (between ideographs and
  kana, never before closing punctuation); Thai, Lao, Khmer and Burmese still break only at
  spaces.
- A larger atlas or a second page: the 2 MB bound is what UI-1 promised; repacking keeps it.
- Flipping each text's alignment when mirroring: alignment by the paragraph's direction does
  it per text, also for an Arabic line in a left-to-right game.

## Consequences

- Modularity: one new file beside the text module, one call in the renderer, a field on an
  unregistered resource; no component or registered resource changes. Scenes without such
  text, and games without a right-to-left table, are untouched.
- Performance (release build, one core of a cloud machine): a cached shaped layout of a
  wrapped Arabic line takes 2 µs and a Chinese one under 1 µs, against 10 µs for an English
  line on the old path; shaping uncached takes 39 µs and 11 µs. Loading a 3,755-character
  Chinese font takes about 40 ms (`UiFontsReady` moves it to the first frame). Single glyph
  bakes are not counted as font loads.
- Graphics: Arabic, Hebrew and other right-to-left scripts, joined forms and marks, Chinese
  and Japanese with correct breaks, all in the same distance-field look. Dense glyphs are
  baked at 32 px, so very large CJK text is softer than Latin of the same size.
- Not done: world panels (`engine-ui3d`) keep their own text path; vertical text; Thai-style
  dictionary breaks; mirrored widget panels, focus order and rotated nodes keep their own
  sides.
- Reference images: the library page (440 Han characters at 14 px, nearly all edge) is
  compared softened (`compare::soften`), as the foliage references are (0384): a glyph
  edge's one-pixel ramp comes from the GPU's `fwidth` and filtering precision, which made
  1.7% of its pixels differ on the Windows runner. The menus are compared plainly.
