# 0520: Two embedded fonts and one glyph atlas for screen and world text

Date: 2026-12-02. Status: accepted. Focuses: graphics first, then modularity and performance.

## Context

Screen text was a 5 by 7 pixel font with capitals only. The world UI module could bake a
distance-field atlas from a font file but shipped no font. Package UI-1 asks for two fonts
that may be embedded, a distance-field atlas shared by screen and world text, baked on
demand and bounded, with kerning, fallback and lower case, accented Latin, Greek and
Cyrillic.

## Decision

1. Fonts. `builtin:sans` is a subset of Inter Regular 4.000 and `builtin:mono` a subset of
   JetBrains Mono Regular 2.304, both under the SIL Open Font License 1.1 and neither with a
   Reserved Font Name, so a subset may keep its name. Subset ranges: Basic Latin to Latin
   Extended-B, combining marks, Greek, Cyrillic, general punctuation, currency, letterlike,
   arrows, mathematical operators, geometric shapes; kerning kept, hinting dropped (the
   rasterizer ignores it). Sizes 164 KB and 56 KB, compiled into the assets crate
   (`crates/marionette-assets/fonts/`). Liberation fonts were rejected: their licence reserves
   the name, so a subset would need renaming. DejaVu was rejected: not the open font licence.
2. The licence text sits beside the fonts (`LICENSE-fonts.txt`) and packaging copies it into
   every game's `licenses/fonts-LICENSE.txt`, named in `THIRD-PARTY.txt`, whenever the binary
   links the assets crate.
3. Atlas code lives in the assets crate behind its `text` feature (on by default):
   `sdf` (the distance transform and the fixed atlas the world UI module bakes, moved from
   that module unchanged, so its pictures stay the same) and `text` (the on-demand atlas and
   layout used by screen text). The world UI module re-exports `sdf` as its `font` module.
   World text moves onto the on-demand atlas when screen and world UI share one model
   (UI-3); until then both use the same distance-field code.
4. The on-demand atlas is one channel, 1,024 texels wide, 256 tall at first, doubling up to
   2,048 (2 MB at most). Glyphs are baked at 48 pixels per em with an 8-pixel field, a block
   of 128 code points at a time, the first time a character of the block is drawn in that
   font. When the atlas is full, a glyph falls to the next font, then to a box. At most 16
   fonts, a bounded kerning memory per font (16,384 pairs, cleared when full), a bounded list
   of load errors.
5. Kerning reads the OpenType `kern` feature's pair adjustments (formats 1 and 2, every
   lookup of the feature summed), else the old `kern` table. The font library alone reads
   only the old table, which most current fonts no longer carry.

## Consequences

Any game gets readable text in many languages with no asset of its own. The first frame
that shows a new block bakes it: about 25 ms on a 4-core cloud runner for Latin, Greek and
Cyrillic together (printed by `font_text_budgets`), a hitch a loading screen hides. Not
covered: right-to-left scripts, shaping of combining marks and ligatures, Chinese, Japanese
and Korean (they need a larger atlas plan); these fall back to boxes. The engine binary grows
by about 220 KB.
