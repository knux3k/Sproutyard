# 0689: Input options

Date: 2026-12-12. Status: accepted (A11Y-3). Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

## Decision

- A player's input options are the unregistered resource `InputOptions` in
  `crates/engine-input/src/options.rs`: `toggle` (actions held by a tap and released by the
  next, `*` for every action), `press_for_hold` (a binding with `hold_ticks` counts on the
  press), `dead_zone` (the sticks' dead zone; 0 keeps each binding's own), `sensitivity`
  (factor on stick and mouse values, then clamped to -1..1), `swap_sticks` and `one_hand`
  (`off`, `left`, `right`).
- They act in the input stage, where devices become action values, so they come before
  recording: the recording keeps the values they produced, and a replay, which sets every
  action directly, gives the same run whatever options the replaying machine has. Toggles
  are applied to the values from bindings before directly set actions, for the same reason.
- The host fills the resource from seven new built-in settings keys (SHP-1): `input.toggle`
  (text: action names separated by commas, or `*`), `input.press_for_hold`,
  `input.dead_zone` (0 to 0.9), `input.sensitivity` (0.25 to 4), `input.swap_sticks`,
  `input.one_hand` and `game_speed` (0.25 to 2). At the defaults the host removes the
  resource, so the input stage runs exactly as before.
- One-hand presets are tables of "this binding reads that input". `left`: bindings on the
  face buttons read the D-pad. `right`: bindings on the D-pad read the face buttons and
  bindings on the left stick read the right stick. An input whose bindings moved away reads
  0 for its own bindings, so one press never drives two places. A preset takes the place of
  `swap_sticks`. A local player's pad (`p<slot>:`) keeps its slot.
- A toggle's state (`ToggleLatch`: actions on, actions pressed last tick) is unregistered
  and travels with the input module's save only when it is not empty, so saves without
  toggles keep their bytes.
- Game speed changes play, so it is game state (area rule). A game allows it with the new
  optional resource `GameSpeedSetting { min, max }`. Only then does the settings host send
  the player's speed as the direct action `time.speed`, when it differs from the speed sent
  last (1 sends nothing). On a tick that action changes, the input stage writes it to
  CORE-1's `TimeControl.scale`, clamped to the game's range and to 0.05..8. The action is
  recorded, so a replay without settings slows the game the same way.

## Why

- Options that work before recording keep replays exact and keep the options out of the
  state hash: two players with different options who make the same actions hash the same,
  and a recording replays to the same hash with every option on
  (`with_toggle_one_tap_holds_and_every_option_replays_to_the_same_hash`).
- An unregistered resource filled by the host is the settings pattern already used for the
  UI scale and quality (decision 0611): nothing is added to a component or a registered
  resource, and a scene without the options runs, hashes and records as before.
- Game speed as a recorded action and an opt-in resource keeps a game that does not offer it
  untouched (no action appears in its `ActionState`), and lets the game bound the range.

## Rejected

- Options as fields of the action map or the bindings file: they belong to the player's
  machine, not to a binding, and a field there would change files every game ships.
- Remapping device events as they arrive (rewriting names in `DeviceState`): a key held
  while the option changes would stay pressed under its old name.
- Game speed written every tick while the setting is not 1: it would undo a game's own slow
  motion. The speed is written only when the player's value changes.
- Recording the options themselves and applying them on replay: a replay would then depend
  on the code that turns devices into actions, which recordings never needed.

## Consequences

- A game that changes `TimeControl.scale` itself keeps its value until the player's speed
  changes again. After a scene change the speed action keeps its value, so a new scene with
  `GameSpeedSetting` gets the speed only on the player's next change.
- Toggled actions read 1 or 0, so a toggle on an axis action gives a held 1, not a held
  direction.
- The presets cover a pad's face buttons, D-pad and sticks only; a game with more inputs
  than one hand reaches combines a preset with rebinding (decision 0510).
- Focus 1: all in the input crate and the settings keys; a game takes the speed by adding
  one resource. Focus 2: one line on the settings skill page and this record; the options
  are read and checked through the existing `settings_get`, `settings_set` and `scene_run`
  operations. Focus 3: without options the binding path is unchanged and allocates nothing;
  with them, only a `p<slot>:` pad remap allocates. Focus 4: nothing is drawn.
