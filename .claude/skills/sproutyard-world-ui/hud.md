# HUD text, bound widgets and previews

Show game values and tie widgets to them with no script (decisions 0528, 0529).

## Tokens in `UiText`

- `{state:score}`: a `GameState` value (the one scripts set with `engine.game.set`).
- `{c:player.Health.value}`: a number of a component; the entity is a scene id or a name.
- A format after `|`: `{state:score|000000}` pads to six digits, `{c:7.Health.value|0.0}`
  keeps one place. Without one, whole numbers draw plain.
- Also `{bind:jump}`, `{setting:quality}`, `{save:slot-1}` (host values).
- A token with nothing behind it is drawn as written: look for braces on screen.
- Only `UiText` nodes resolve tokens; labels inside a `UiContent` panel do not yet.

## Bound widgets: `UiBind`

On the panel entity, beside `UiContent`:
`{"binds": [{"item": "volume", "to": "state:volume", "seen": 0, "live": false}]}`.

- `to`: `state:<key>`, `c:<entity>.<Component>.<field>` or `setting:<key>`.
- Works on a Slider, Progress, Toggle (0 or 1) and a List's selected row; `item` is its id.
- Both ways: the first tick the source's value goes into the widget (a source with none takes
  the widget's); then the one that moved wins. A `setting:` goes one way, to the host.
- Leave `seen` and `live` as written; they are the sync's memory.
- A wrong `to` is refused at load. A missing item gives one `ui_bind_failed` event.

## See a menu without a game: `ui_preview`

`sproutyard op ui_preview '{"prefab":"ui/hud.prefab.json","sizes":["1280x720"],"state":{"score":42}}'`
draws the prefab alone to `.sproutyard/ui-preview/` and returns each file's hash plus the
`ui_layout` rectangles and warnings (`ui.text_overflow`, `ui.outside_window`).
