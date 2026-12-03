# Screen text in real fonts

Without anything else a `UiText` uses the 5x7 bitmap font: capitals only, basic English.
For anything a player reads, give it a real font (decision 0521).

## One text

Add `UiTextStyle` beside `UiText` and `UiNode`:

```json
"UiTextStyle": { "font": "builtin:sans", "align": "Left", "wrap": true, "line_height": 1.0,
  "outline": { "width": 0, "color": { "r": 0, "g": 0, "b": 0, "a": 0 } },
  "shadow": { "offset": { "x": 0, "y": 0 }, "color": { "r": 0, "g": 0, "b": 0, "a": 0 } } }
```

- `font`: `builtin:sans`, `builtin:mono`, or a `.ttf` / `.otf` file relative to the scene.
  Several names separated by commas are tried in order for each character (a game font,
  then one with more alphabets); `builtin:sans` always comes last, then a box.
- `UiText.size` is pixels per em; text keeps its case.
- `align`: Left, Center or Right, inside the node's width. `wrap` breaks lines at the
  node's width (after spaces; a word wider than the line breaks inside). `\n` always breaks.
- `line_height` multiplies the font's own spacing (0 means 1).
- `outline.width` in pixels, at most about an eighth of the size; `shadow.offset` in pixels
  (+y down). Zero means none.

## The whole game

Resource `UiFontDefault { "font": "builtin:sans" }` draws every `UiText` without its own
style in that font, left aligned, not wrapped. Remove it to get the bitmap font back.

## No pause the first time a font shows

A font loads the first time a text in it is drawn, which pauses that frame (several ms per
font). List every font a scene's text can use in the resource
`UiFontsReady { "fonts": ["fonts/Title-Bold.ttf", "fonts/Body.ttf"] }`: they load with the
scene's first frame instead, with every letter and sign up to U+00FF (decisions 0713, 0714). The `UiFontDefault` font always does. The
window's frame numbers count fonts loaded later as `late_fonts`: aim for 0.

## Check it without looking

`observe_text` with `scene` (or `session`) and the entity `id` returns the lines as laid out,
the size the text needs, `overflow` (it does not fit its node) and `missing` (characters no
font has, drawn as boxes). Fix overflow by widening the node, wrapping, or a smaller size.
Then `observe_screenshot` once to see it.

## Fonts you add

Only fonts whose licence allows embedding in a game (the open font licence or CC0). Put the
licence file next to the font and list it in the game's asset licence list. The two
built-in fonts' licence is added to packaged games by `package_build`.

## Scaling with the window

Lay screen UI out for one size and insert the `ScreenUiScale` resource
(`{ "reference": { "x": 1280, "y": 720 }, "mode": "Expand", "match_height": 0.5 }`): nodes, clips, text
sizes and clicks scale with the window (decision 0322). Without it, sizes are window pixels.

A player's own size (0.75 to 2, decision 0522) multiplies it: `--ui-scale 1.25` on a windowed
run, field ui_scale of `observe_screenshot`. It is never saved or hashed.

`UiRotate { "degrees": -12, "pivot": { "x": 0.5, "y": 0.5 } }` beside `UiNode` turns a node
clockwise about a point of it (decision 0523); clicks follow, its clip turns with it.

## Check a layout at many window sizes

`ui_layout` with `scene` (or `session`), `sizes` (`["1280x720", "800x600"]`) and optional
`player_scale`: every node's rectangle per size, paged, and warnings `ui.text_overflow`,
`ui.outside_window`, `ui.buttons_overlap`. Fix until `warning_count` is 0, then one screenshot.
