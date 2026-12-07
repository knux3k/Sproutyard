# Controls: bindings, rebinding and prompts

Actions live in the action map (`*.actions.json`, named by resource `InputConfig`). Scripts
read actions, never keys. Recordings hold action changes, so replays ignore bindings.

1. A binding is `{"input": "key:KeyS"}` (pads: `pad:South`, `axis:LeftStickX`, up and right
   +) plus options: `scale` (-1 for the other way of an
   axis), `modifiers` (`["key:ControlLeft"]` for Ctrl+S), `hold_ticks` (counts once held
   that long) or `double_tap_ticks` (counts while the second press of a quick pair is held).
   An action's `set` names its action set: rebinds conflict only inside one set (a menu set
   can reuse game keys).
2. Prompts: write `{bind:jump}` in any `UiText` (screen or world canvas). It draws the
   player's current binding (`SPACE`, `CTRL+S`, `HOLD E`), or the pad name (`A`, `LB`) once
   a pad was used last. Text only; pad glyph images are not there yet.
3. Rebinding from a menu: set resource `RebindRequest` (`action`, `slot` = which binding,
   `swap` = take the key from another action instead of refusing, `reset` = back to the
   shipped bindings; action `*` resets all). The window takes the next key, button or
   stick push (Escape cancels), writes the player's file and answers with action
   `input.rebind` for one tick: 1 bound, 2 swapped, 3 reset, -1 conflict, -2 cancelled,
   -3 unknown action, -4 not saved. The request empties itself on the answer.
4. Where the file lives: a packaged game keeps `input-bindings.json` beside its saves;
   `sproutyard run --bindings <file>` for a run. Headless runs pass the device events of
   `--input` through the same capture, so a scripted test can rebind.
5. Without a menu: operations `input_bindings` (labels and effective bindings),
   `input_rebind` (code `input.bind_conflict` on a clash, or `swap`) and
   `input_bindings_reset`, all on a bindings file.
6. Check: `scene_run` with `bindings` and `record`, then look for the action in the
   recording; prompt pixels with a screenshot.

Picking things up, carrying and throwing with a mouse, a pad or a tracked hand is one
`Hand` component: the hands page of skill `sproutyard-make-vr`.
