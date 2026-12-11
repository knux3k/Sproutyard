# 0513: Typed text is recorded input, and one text field widget serves screen and world

Date: 2026-12-11. Status: accepted. Roadmap package INP-3. Focuses: modularity, token use and
performance checked.

## Context

Games need names, chat lines and search boxes. The area rules say what the simulation reads
from a device arrives as recorded input, so a replay and a lockstep peer see the same thing,
and recordings hold action changes, not key states. A key state cannot carry what a person
typed: a dead key, an input method or a paste makes text that no key names. Screen and world
UI share one widget model (UI-3).

## Decision

1. `InputEvent` gains two optional fields, `text` (a committed string from the operating
   system, 1 to 1024 bytes) and `edit` (a caret or selection key named by
   `engine_core::text_entry::Edit`: `backspace`, `delete`, `left`, `right`, `home`, `end`,
   `select_left`, `select_right`, `select_home`, `select_end`, `select_all`, `copy`, `cut`,
   `enter`). An event has exactly one of `input`, `action`, `text` and `edit`; `value` may be
   left out. Files from before load unchanged. The input stage puts a tick's text and edit
   events (at most 64) into `TypedText` for that tick and writes them into the recording as
   they came, beside the action changes.
2. `UiWidget::TextField { text, hint, max_chars, lines, caret, anchor }` is a new widget
   variant of the existing panel model, so it works in world panels, screen panels and on
   world canvases alike. Caret, selection and the limit count extended grapheme clusters
   (`unicode-segmentation`): a letter with a combining accent or a flag is one caret step and
   one Backspace. The text is kept as typed, not normalised, so a replay rebuilds it byte for
   byte. `max_chars` 0 means the cap of 4096. Control characters are dropped; line breaks are
   spaces in a one-line field.
3. The edited field is the resource `UiTextEdit { panel, item }`, simulation state like
   `UiFocus`: a press on a field edits it and puts the caret at the press, a press on anything
   else ends it, and with `UiNavigation` player 0's focus coming onto a field edits it (text
   fields take focus). Changes give `UiEventKind::Text`, Enter in a one-line field gives
   `Submit`; both carry the length in characters.
4. The host is told through `TextEntry { active, multiline }`, never hashed: while a field is
   edited the window turns on the input method, sends typed text (key text, or input method
   commits once one is connected) and caret keys as events, and does not feed those keys as
   device inputs, so typing a name does not also jump. Up, Down, Tab and Escape stay device
   keys, so focus can leave a field.
5. A one-line field scrolls sideways to keep its caret inside; a field of several lines wraps
   at its width (after spaces, inside a word only when it is wider than the row) and shows
   the `lines` rows that hold the caret. Glyphs are cropped at the box. Nothing about the
   view is stored: it follows from the text and the caret. Panel fonts may be `builtin:sans`
   and `builtin:mono`, so world panels can show lower case and accents.
6. Stability: a mode may set `random_text` for seeded random typing; `render-ui-text` uses it.

## Rejected

- Text as key presses replayed through the keyboard layout: the result depends on the
  player's layout and input method, which never enter the hash.
- Edits as control characters inside `text` (`\u{8}` for Backspace): arrows and selection
  have none, and a readable name in an events file is easier to write and check.
- Caret in bytes or code points: Backspace would split a letter from its accent or a flag in
  half; a limit in bytes would cut a name in the middle of a character.
- A second widget system for text (a `UiText` with an editable flag): UI-3 keeps one model.

## Consequences

Scenes without text fields hold nothing new: no resource is inserted, the drift hash and every
pinned hash stay the same. The input method's composition (preedit) is not drawn yet, and a
caret does not blink. Up and Down do not move the caret between rows. An on-screen keyboard
(pads, headsets, Steam Deck) is later work, listed in the roadmap.
