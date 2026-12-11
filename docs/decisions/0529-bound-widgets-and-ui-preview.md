# 0529: Bound widgets and the UI preview

Date: 2026-12-11. Status: accepted. Roadmap package UI-5. Focuses: modularity; token use
(one call shows a menu at several sizes); performance and graphics unaffected.

## Context

A settings menu is a list of sliders and switches that mirror a value. Without a binding a
script copies each value both ways, every tick. An agent also cannot see a menu without
building a scene around it.

## Decision

1. New optional component `UiBind { binds: [UiBinding { item, to, seen, live }] }` on a panel
   entity (one with `UiContent`). `item` is the item's id, `to` is `state:<key>`,
   `c:<entity>.<Component>.<field>` or `setting:<key>`. Widgets that carry a value work: a
   slider, a progress bar, a toggle (0 or 1, `true` in `GameState`) and a list's selected row.
   No existing component changes.
2. The sync runs in `Stage::Input` right after pointers and focus, so a drag reaches its
   source on the same tick. The first tick takes the source's value into the widget; a source
   with no value takes the widget's. After that the widget that moved wins and writes the
   source; else a source that moved writes the widget. `seen` and `live` are the sync's memory;
   they are saved and hashed, so a restored world continues without a jump.
3. `setting:` goes one way: a moved widget sets `SettingsRequest` (the host answers and writes
   the file, decision 0611). The player's setting never enters the widget, because settings
   differ per machine and widget values are hashed (area rule). The setting's value is shown
   with `{setting:<key>}` text. Reading a setting into a widget is the pending part of UI-5.
4. `UiBind` has a value rule: an empty `item` or a `to` of another form is refused when the
   scene loads, with the binding's place in the message. A binding whose item is missing or
   is not a value widget reports one `ui_bind_failed` event with `ui.bind_no_item` or
   `ui.bind_not_a_value` and then stays quiet.
5. Operation `ui_preview { prefab, sizes, state, ticks, player_scale, out_dir }`: the prefab
   (CORE-4) goes alone in a scratch scene with one camera and the given `GameState`, runs
   `ticks` (default 2), is drawn to a PNG per size (at most 4, default 1280x720 and 1920x1080)
   under `.sproutyard/ui-preview/` and answers with each file's hash and the `ui_layout`
   rectangles and warnings. `ui_layout` and `ui_preview` share one layout function.
   The project's files are not changed except for the images.

## Focuses

Modularity: bindings are data on the panel; a game adds no script for a settings menu.
Token use: one `ui_preview` call replaces build, run and screenshot calls and answers in about
2 KB. Performance: a world without `UiBind` pays one archetype scan; bound panels do one read
per binding per tick. Graphics unaffected.
