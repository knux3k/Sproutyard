# 0521: UiTextStyle and UiFontDefault: how screen text chooses a font and lays out

Date: 2026-12-02. Status: accepted. Focuses: graphics and token use; performance checked.

## Context

`UiText { text, size, color }` must keep its fields and its pixels (`examples/reference/ui.png`).
UI-1 asks for an optional style beside it and a default that styles every text, wrapping to
the node width, alignment, and a measured size the layout can use.

## Decision

1. New component `UiTextStyle { font, align, wrap, line_height, outline, shadow }` with
   `TextAlign` (`Left`, `Center`, `Right`), `UiTextOutline { width, color }` and
   `UiTextShadow { offset, color }`; new resource `UiFontDefault { font }`. A text with a style
   uses it; a text without one uses `UiTextStyle::plain(default font)` (left, not wrapped, so
   a game that only adds the resource keeps its line breaks); without both, the bitmap font
   as before. Presentation only: no system reads them, so state hashes do not change.
2. `font` is a chain: comma-separated names tried per character, then the scene's default,
   then `builtin:sans`, then a box. Text keeps its case; `size` is pixels per em.
3. Layout (`marionette_assets::text`): greedy lines, breaking after runs of spaces; a word
   wider than the line breaks between characters; spaces at a wrap are dropped; `\n` always
   breaks; kerning never spans a line start. Lines align inside the node's width (or the
   widest line when the node has none). Line starts and baselines snap to whole pixels.
4. Drawing: a pass of its own (`crates/marionette-render/src/ui_text.rs`, shader
   `ui_text.wgsl`) so the bitmap path in `renderer.rs` is untouched. UI batches become
   `Image` or `Text` runs in layer order; each text emits shadow quads, then outline quads,
   then letters, all from one atlas with one edge value per vertex and one pixel of
   anti-aliasing from the field's screen-space slope. Clips cut glyph quads like other UI.
5. Checking without eyes: operation `observe_text` returns the lines as laid out, the
   measured size, `overflow` and `missing`. It lays out with the same code as the renderer.
6. Budget: laying out 2,000 glyphs (the CPU part of drawing them) stays under 0.5 ms
   (`font_text_budgets`; 0.09 ms measured on a 4-core cloud runner). The GPU draws all font
   text of a frame in one call per run between image layers.

## Consequences

The editor overlay and games keep using the bitmap font until they opt in. The UI scale of
UI-2 (decision 0322) multiplies font sizes like bitmap sizes when it lands. Text tokens
(`{bind:...}`) and localisation come with INP-1 and L10N-1. Not checked: how text looks on a
hardware GPU and on a high-density screen (only the software rasterizer drew the reference).
