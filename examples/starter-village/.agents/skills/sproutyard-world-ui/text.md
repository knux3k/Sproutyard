# Text fields: names, chat lines, search boxes

A TextField item of `UiContent` works in world panels, screen panels and on canvases alike (decisions
0513, 0514).

## Setup

- Widget TextField with `text`, `hint`, `max_chars`, `lines`, `caret`, `anchor`: `hint` shows dimmed
  while empty; `max_chars` 0 means 4096; `lines` 1 scrolls sideways, more wrap at the width
  and show the rows around the caret. `caret` and `anchor` are the selection's ends, counted
  in characters as a person sees them (a letter with its accent is one).
- Panel text in lower case and accents needs a real font: resource `UiFontConfig { font:
  "builtin:sans" }` (or a font file beside the scene).

## Which field gets the typing

Resource `UiTextEdit { panel, item }` (saved and hashed). A press on a field edits it and
places the caret; a press on anything else ends it. With `UiNavigation`, focus coming onto
a field edits it. A scene or script may set it to start with a field ready.

## Reading what was typed

The text is in the item: read `UiContent` (scripts) or `ui3d_panels` (agents: kind `text`,
`text` cut to 120 bytes). The UI events of the tick have kind Text when it changed and Submit on Enter in a
one-line field (value: length in characters).

## Typing from a test or an agent

Input events `{"tick": 5, "text": "Zoë"}` and `{"tick": 6, "edit": "backspace"}` in any
events file, replay or scenario input. Edits: `backspace`, `delete`, `left`, `right`,
`home`, `end`, `select_left`, `select_right`, `select_home`, `select_end`, `select_all`,
`copy`, `cut`, `enter`. Recordings keep them, so a replay types the same.

## In a window

While a field is edited the window sends typed text (with dead keys and input methods) and
caret keys as these events and holds them back from the game's key bindings; Up, Down, Tab
and Escape still reach the game. Ctrl+V pastes as text; copy and cut go to the system
clipboard. Headless runs never touch the clipboard.
