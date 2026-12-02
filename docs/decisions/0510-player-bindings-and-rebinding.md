# 0510: Player bindings and rebinding

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance), 4 (graphics).

## Context

Bindings were the shipped action map (`*.actions.json`, named by `InputConfig`). A player
could not change them and text could not show them (roadmap INP-1). Bindings differ per
player machine, so they must never enter the state hash, and a recording must replay the
same whatever the player bound.

## Decision

- **The per-user file** (`marionette.input-bindings`, version 1) has the action map's shape:
  `{"format", "version", "actions": {name: {"bindings": [...]}}}`. An action listed there
  replaces the shipped action's whole binding list; other actions keep the shipped ones. An
  action the game no longer has is kept in the file and ignored. A file that cannot be read
  is reported (`input.bindings`) and the shipped map is used: a broken player file never
  stops a game.
- **Who applies it**: the host. `marionette_input::host::HostBindings` is a plain struct the
  window loop, a headless run asked with `--bindings`, and the operations use. It keeps the
  shipped map (for resets), the player's file, a capture in progress and the device used
  last. Packaged games keep the file beside their saves (`<data>/<game>/input-bindings.json`);
  `marionette run` uses one only with `--bindings`. Tests and headless runs ignore it
  otherwise.
- **Asking for a rebind** is simulation: the game sets the registered resource
  `RebindRequest {action, slot, swap, reset}` (an empty `action` is no request). The host reads
  it after the ticks of a frame (the `WindowControl` pattern, decision 0174), takes the next
  key, button or axis push past half (Escape cancels; a modifier held while another input is
  pressed becomes the binding's modifier; a modifier pressed and released alone is bound
  itself), writes the file and changes the live `ActionMap`.
- **The answer is recorded input**: the host queues the direct action `input.rebind` with a
  stable value for one tick: 1 bound, 2 bound by swapping, 3 reset, -1 refused (conflict),
  -2 cancelled, -3 unknown action, -4 bound for this run but the file was not written. The
  input stage clears `RebindRequest.action` on the tick a nonzero answer arrives, so a
  replay clears it on the same tick without any host.
- **Conflicts** are checked inside an action set: actions with the same optional `set` in the
  action map (empty by default, so one set). The same input with the same modifiers and the
  same sign of scale in another action (or another slot of the same action) conflicts.
  `swap: false` refuses with code `input.bind_conflict`; `swap: true` gives the other binding
  the old binding of the slot (or removes it when the slot was new). The binding's options
  (hold, double tap) stay with the slot; only its input and modifiers change.
- **Replays**: recordings hold action changes, not keys, so a recording made before a rebind
  replays to the same hash after it. Nothing about bindings is registered, saved or hashed;
  only `RebindRequest` and the `input.rebind` answer are, and both replay.
- **Prompts**: `{bind:<action>}` in any `UiText` (screen and world canvases) is replaced at
  draw time from the unregistered core resource `BindingLabels`, which the host refills when
  bindings or the device kind change: a keyboard and mouse label (`SPACE`, `CTRL+S`, `HOLD E`,
  `LEFT MOUSE`) or a pad label (`A`, `LB`, `LEFT STICK`) after a pad was used last. A token for
  an action without a label is drawn as written. Pad glyph images wait for the CC0 prompt set
  (AST-10); text labels stand in until then.
- **Operations** for agents: `input_bindings` (effective bindings and labels), `input_rebind`
  (the conflict rules without a device) and `input_bindings_reset`, all on a bindings file.

## Consequences

- Scenes without `RebindRequest`, `--bindings` or tokens run, hash and draw as before.
- A lockstep peer sees only the recorded answer; each player keeps their own bindings.
- Modifier bindings do not hide the plain binding of the same key (Ctrl+S also presses an
  action bound to S): kept simple; a game that needs it uses separate action sets.
- Unchecked without a person: real key capture in a window, real pads, the packaged game's
  file across two launches by a player.
