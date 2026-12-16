# Controls: bindings, rebinding and prompts

Actions live in the action map (`*.actions.json`, named by resource `InputConfig`). Scripts
read actions, never keys. Recordings hold action changes, so replays ignore bindings.

1. A binding is `{"input": "key:KeyS"}` (pads: `pad:South`, `axis:LeftStickX`, up and right
   +) plus options: `scale` (-1 for the other way of an
   axis), `modifiers` (`["key:ControlLeft"]` for Ctrl+S), `hold_ticks` (counts once held
   that long) or `double_tap_ticks` (counts while the second press of a quick pair is held).
   `dead_zone` (0 up to 1; a stick axis reads 0 inside a round zone, then rises from 0) and
   `curve` (0.5, 1, 2, 3 or 4: the size to that power) shape analog inputs.
   An action's `set` names its action set: rebinds conflict only inside one set (a menu set
   can reuse game keys). Resource `ActionSets` (`active: ["menu"]`) says which sets listen;
   others read 0, so a menu swallows gameplay. Actions without a set always listen; no
   resource means all listen. Switching mid-press releases the old action that tick.
2. Prompts: write `{bind:jump}` in any `UiText` (screen or world canvas). It draws the
   player's current binding (`SPACE`, `CTRL+S`, `HOLD E`), or the pad name (`A`, `LB`) once
   a pad was used last. Pad pictures (screen text, decision 0757): name a prompt set in the
   font list (`UiFontDefault` `"builtin:sans,ui/pad.prompts.json"`); the file is
   `{"format":"sproutyard.prompts","version":1,"pad":{"South":"a.png","LeftTrigger":"lb.png"}}`
   with PNGs beside it (button names as in `pad:` bindings, plus LeftStick and RightStick for the sticks).
   Pictures take the text colour from the PNG's alpha: use outline art. A button without a
   picture draws a box; without a set the text stays.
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
6. Local players on pads: window flag `--pad-players N` (2 to 4): each pad joins the lowest
   free slot with its first button press, and `p<slot>.<action>` (`p0.jump`) is that pad's
   copy of every action that has a pad binding. A scripted pad is the device `p1:pad:South`
   or `p1:axis:LeftStickX` in an input file. Actions `pads.connected`, `pads.joined` and
   `p<slot>.connected` tell a game who is there; an unplugged pad releases all it held.
7. Rumble: script `engine.setResource("RumbleRequest", {serial: last + 1, player, low,
   high, seconds})` (strengths 0 to 1). It is logged as event `rumble` (headless too); the
   window shakes that player's pad. A pad `Hand` rumbles by itself on touch, grab, strain
   and impact (decision 0758), for the player of its `p<slot>.` actions.
8. Check: `scene_run` with `bindings` and `record`, then look for the action in the
   recording; prompt pixels with a screenshot.

Picking things up, carrying and throwing with a mouse, a pad or a tracked hand is one
`Hand` component: the hands page of skill `sproutyard-make-vr`.
