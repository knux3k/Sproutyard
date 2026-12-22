# Roadmap: input (INP)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Moved out of [input-ui.md](input-ui.md) on 2026-12-11, unchanged, before
that page reached the size limit (decision 0334); the area rules are that page's. Decision
numbers: INP 0510 to 0519 (spare used by INP-6; INP-7 holds a number lent by XR, decision
0334).

## Area rules

- Recordings hold action changes, not keys (`crates/engine-input/src/lib.rs`). Anything the
  simulation reads from a device must arrive as a recorded input event, so a replay and a
  lockstep peer see the same thing. That includes pointer position, window shape and typed
  text.
- What differs per player machine never enters the state hash: key bindings, the language,
  the UI scale a player chose, which device was used last. The simulation asks through a
  resource the host reads (the pattern of `WindowControl`, decision 0174), and text shows such
  values through tokens resolved at draw time: `{bind:jump}`, `{t:menu.start}`, `{set:audio.music}`.
- `UiNode`, `UiText`, `UiImage`, `UiButton` and the action map format keep their fields. New
  behaviour is a new optional component or resource; a scene without it draws the same
  pixels (`examples/reference/ui.png` must not change).
- Screen UI and world UI share one model after UI-3. Do not add a widget to only one of them.
- Every UI feature has a check that needs no eyes: resolved rectangles from `ui_layout`
  (UI-2), a pixel test, or a reference image. Text that does not fit is a reported warning.
- Hardware checks (real pads, rumble, touch screens) are owner sessions
  ([owner.md](owner.md)): name the check in your `Unchecked` line and the session in your
  status line.

## INP-1 Rebinding and per-player bindings

- Status (INP-1): done 2026-12-02, PR 146, level usable, OWN-4 pending, OWN-8 pending
- Proof (INP-1): `cargo test -p engine-cli --test rebind` (device-script rebind, next run via `--bindings`, replay hash, conflict/swap/reset ops, packaged smoke keeps bindings, reference images `rebind.png` and `rebind-rebound.png`); unit tests in `engine-input`; stability mode `input-rebind`. Pad pictures (0757): `engine-input --lib` (`pad_prompts_*`), `engine-agent --lib prompt_names_match_the_assets_list`, `engine-assets --lib prompt`, `engine-render --test render a_prompt_set_draws_a_pad_button_picture_in_text` (`SPROUTYARD_REQUIRE_GPU=1`). Linux x64 cloud VM, software GPU.
- Unchecked (INP-1): key capture in a real window and real pads (OWN-8), a person rebinding in a packaged game across launches (OWN-4); controller buttons captured by a rebind in a worn headset (0770 passes them on); pictures are one colour (outline art), screen text only, no manifest for the pool's packs yet.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: UI-6 controls menu, A11Y-3, SHP-1.
- Decisions: 0510, 0511.
- Touches: `crates/engine-input/src/lib.rs`, `crates/engine-render/src/window.rs`
  (device events), `crates/engine-cli/src/packaged.rs`. Collides with: the editor
  workstream if it changes window event handling; FRM-1 and CORE-1 in the window loop.

**Why.** Players expect to change controls, and many need to. Store pages and platform
checks ask for it. On-screen prompts must show the key the player really has.

**Today.** Bindings are the shipped action map (`*.actions.json`, named by `InputConfig`). A
player cannot change them. Text cannot show a binding.

**Build.**
1. A per-user file in the game's user data folder (`marionette.input-bindings`, version 1)
   that replaces bindings per action. The host applies it over the shipped map when a
   person plays; headless runs and tests ignore it unless asked.
2. Rebinding: the game sets a request resource (action and binding slot); the host takes the
   next key, button or axis, checks conflicts inside the active action set (swap or refuse,
   a setting), writes the file, updates the live map and reports back as an input event the
   UI can read. Reset to defaults per action and for all.
3. Tokens: `{bind:<action>}` in any UI text draws the current binding as a key name or a pad
   glyph, following the device used last. Glyph images come from a CC0 prompt set in the
   assets pool (AST-10).
4. Bindings can combine: a modifier plus a key, and hold or double-tap as binding options.

**Done when.** A scripted device test rebinds jump and the next run uses the new key; a
recording made before rebinding replays to the same hash after it; two prompts in a
reference image change with the binding; conflicts give a stable code; the packaged smoke
test keeps bindings across runs.

## INP-2 Pointer position and clicks in the world

- Status (INP-2): done 2026-12-06, PR 219, level usable, OWN-8 pending
- Proof (INP-2): `cargo test -p engine-cli --test pointer` (a script clicks two cubes through `screenRay` and `raycast` and misses in between; window feed at 1200x600 and 600x300 gives one hash; recordings replay to it; split-screen views take the pointer), unit tests in `engine-core` (`pointer`) and `engine-render` (`screen_pointer`). Linux x64 cloud VM.
- Unchecked (INP-2): a real cursor in a window, hover highlight on screen panels and buttons by eye (OWN-8); camera scale is ignored.
- Tier: Sonnet. Size: M. Wave: 1. Escalate if a value would have to bypass recorded input.
- Needs: SCR-1 merged (script files).
- Decisions: 0512.
- Touches: `crates/engine-render/src/window.rs`, `crates/engine-input/src/lib.rs`,
  script host and typings.

**Why.** Scripts cannot read where the cursor is, so there is no clicking on the world:
strategy games, point-and-click, aiming with a mouse cursor, drag and drop. The porting
table lists `Input.mousePosition` and `Screen.width` as gaps.

**Today.** The window feeds mouse movement (`axis:MouseX`, `axis:MouseY`) and buttons, and
presses `UiButton`s itself. No position reaches the simulation.

**Build.**
1. Directly set actions `pointer.x` and `pointer.y` (0 to 1 across the game view),
   `pointer.inside` and `window.aspect` (width over height), set by the window and recorded
   like any action (decision 0512: device inputs reach a recording only through a binding).
2. Scripts: `engine.pointer` (`x`, `y`, `inside`), `engine.screenRay(x, y, camera)` and
   `engine.worldToScreen(position, camera)`, computed from the recorded values and the
   camera's components only.
3. Hover: the window records `pointer.hover` (the `UiButton` under the cursor) and, with no
   press held, the `ui.screen.*` actions over screen panels (UI-4 moves focus with it).

**Done when.** A scripted-input test clicks a cube in a scene through `screenRay` and
`engine.raycast`; the same recording at another window size gives the same hash; typings,
reference docs and the script skill updated.

**Not in this package.** Touch contacts and gestures (with PLT-3).

## INP-3 Text entry

- Status (INP-3): done 2026-12-11, PR 384, level usable, OWN-4 pending
- Proof (INP-3): `cargo test -p engine-ui3d --test text` (a name typed with a combining accent, an input-method letter, Backspace, a selection and a paste replays from its recording to the same hash; old event files load; press, focus and Enter; copy request; fields clip and wrap) matches `examples/reference/ui-text.png`; unit tests `text_field`, `text_keys`, `text_entry`; stability `render-ui-text` random typing, 36,000 ticks; drift hash kept. Linux x64 cloud VM, lavapipe.
- Unchecked (INP-3): real keyboard, dead keys, an input method and the system clipboard in a window (OWN-4); composition text is not drawn; no caret blink; Up and Down do not move between rows. Later: an on-screen keyboard for pads and headsets.
- Tier: Opus. Size: M. Wave: 2.
- Needs: UI-3.
- Decisions: 0513, 0514.
- Touches: the input crate (event format), window, the widget code.

**Build.** A text variant of `InputEvent` (committed strings from the operating system,
including composed characters), recorded and replayed; a `TextField` widget with a caret,
selection and a length limit; paste as a text event and copy as a host request. Old event
files still load.

**Done when.** A recording that types a name with composed characters replays to the same
hash; the field wraps and clips per UI-1 and UI-2; an on-screen keyboard is listed as later.

## INP-4 Gamepads done properly

- Status (INP-4): done 2026-12-10, PR 327, level usable, OWN-8 pending
- Proof (INP-4): `cargo test -p engine-input --lib` (pinned dead zone and curve values, radial zone, two slots, rumble event), `-p engine-gamepad` (slots, join, unplug release), `cargo test -p engine-cli --test pads` (two scripted pads drive two characters; script rumble in the log; recording replays to its hash). Linux x64 cloud VM, no pad.
- Unchecked (INP-4): real pads (feel of the zone, rumble motors, plug and unplug, joining; OWN-8); `--pad-players` window flag built, not run. Rumble for hands (INP-6) is its own part.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0515.
- Touches: `crates/engine-gamepad/src/lib.rs`, the window's pad polling, the action map
  parser.

**Today.** All pads feed the same names (one local player); `poll_by_pad` exists for games
that read pads themselves. No dead zones or curves, no rumble.

**Build.**
1. Optional `dead_zone` and `curve` on an axis binding in the action map (radial dead zone
   for stick pairs).
2. Local players: a per-user or per-run mapping from pad to player slot feeding
   `p<slot>.<action>` (the naming of decision 0211), with join on first button press.
3. Rumble: the game writes a request (player, low and high strength, seconds); the host
   applies it through the pad library; headless runs ignore it.
4. Pads that connect or disconnect while playing release held inputs and report an input
   event the game can show.

**Done when.** Unit tests cover dead zones and curves with pinned values; a two-pad scripted
test drives two characters; rumble requests appear in the event log; hardware checks wait
for an owner session (`OWN-8 pending`).

## INP-5 Action sets

- Status (INP-5): done 2026-12-11, PR 372, level usable
- Proof (INP-5): `cargo test -p engine-input --lib sets` (one key drives two actions in two sets, one at a time; a switch mid-press releases the old action; no resource reads as before; player copies; replay), `cargo test -p engine-cli --test action_sets` (a script switches sets while Space is held; the recording replays to its hash). Linux x64 cloud VM.
- Unchecked (INP-5): no proof game or kit uses sets yet. A player copy (`p2.jump`) that first appears at 0 is missed by the recorder (INP-4), not fixed here. The conflict check inside a set was already on main (decision 0510).
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: INP-1.
- Decisions: 0516.
- Touches: the input crate.

**Build.** Named sets of actions in the map (gameplay, menu, vehicle) and a resource that
says which are active, so one key can mean different things and a menu can swallow gameplay
input. Rebinding conflicts are checked inside a set.

**Done when.** A test shows the same key driving two actions in two sets, one at a time;
switching sets mid-press releases the old action.

## INP-6 Hands: point, grab, carry and throw with any device

- Status (INP-6): done 2026-12-07, PR 261, level usable, OWN-3 pending, OWN-8 pending
- Proof (INP-6): `cargo test -p engine-cli --test hands` (scripted mouse, pad and tracked poses each carry a box round a wall into a target; recordings replay to their hashes; ground and agent kinds reach the script; code grab), `--test xr` (headset hashes equal to main's at 100/300/600 ticks), unit tests in `engine-hands`; stability mode `hands-throw` (216,000 ticks, tick p99 0.07 ms). Pad rumble (0758): the pad case of `--test hands` finds `rumble` events and the mouse and headset cases none; `-p engine-hands --lib rumble`. Linux x64 cloud VM.
- Unchecked (INP-6): haptics on a worn headset (OWN-3), a real mouse and pad and how the rumble feels (OWN-8); a cursor change in the window is not built; `ViewScale` scaling waits for WLD-12.
- Tier: Opus. Size: L. Wave: 2.
- Needs: INP-2. INP-4 for pad rumble (without it rumble is a part left pending).
- Decisions: 0517, 0518, 0519.
- Touches: a new crate for hands, `crates/engine-xr/src/systems.rs` (grab moves out
  behind the same component names), script host, agent operations.

**Today.** Grab, hold, throw and haptics exist for tracked controllers only, inside the
headset module (`Grabbable`, `Held`, `XrHaptics`). A mouse can click the world (INP-2) and
cannot pick anything up, so a game writes its interaction twice.

**Build.**
1. Component `Hand { source, reach, strength }`, where `source` is a pointer, a pad or a
   tracked hand. All three produce the same recorded inputs: a ray or a pose, a grip
   amount, a trigger amount. A mouse hand moves on the surface under the cursor and in
   depth with the wheel.
2. Engine-written `HandTarget`: what the hand points at (entity, point, normal, distance,
   and a kind from the ray hook: a body, the ground, a crowd agent, fluid), so the game
   decides what a grab there means.
3. `Grabbable` and `Held` keep their names and fields and move here; the headset module
   uses them from here, so scene files do not change. Carry by velocity as today, with a
   reach and a strength; throw from the hand's recent motion; two hands on one object.
   `ViewScale` (WLD-12) scales reach and throw.
4. `HandFeedback` events (touch, grab, strain, impact with a strength) that each device
   plays its own way: a haptic pulse, pad rumble, a cursor change.
5. Operations and script calls: `hand_state`, grab and release from code, and
   `input_script` steps that move a hand, so every interaction is tested headless.

**Cost.** Two hands: two rays and one shape cast a tick, under 0.1 ms.

**Done when.** One scenario (pick up a box, carry it round a wall, throw it at a target)
passes with a scripted mouse, a scripted pad and scripted tracked poses, and the three
recordings replay to their hashes; the headset tests and hashes are unchanged; a grab on
ground or on a crowd agent reaches the script as a target kind; a skill page.

## INP-7 Hand gestures: what a hand is doing, from any device

- Status (INP-7): done 2026-12-11, PR 388, level usable, OWN-3 pending, bare tracked hands pending
- Proof (INP-7): `cargo test -p engine-cli --test hand_gestures` (all 12 of the first set from scripted tracked poses, a pad and a mouse reach the script by name; recordings replay; a template fires; slow strike and one-handed clap do not), unit near misses in `engine-hands`; `--test hands`, `--test xr` unchanged; stability `hand-gestures` (216,000 ticks, p99 0.11 ms). Linux x64 cloud VM.
- Unchecked (INP-7): gesture haptics on a worn headset (OWN-3); real mouse and pad feel; finger joints (XR-3).
- Tier: Opus. Size: M. Wave: 2.
- Needs: INP-6; ANI-9 to show them. XR-3 for bare tracked hands (without it gestures come
  from controllers, pads and the mouse, and that part is left pending).
- Decisions: 0609.
- Touches: `crates/engine-hands` (new files), `crates/engine-hands/src/steps.rs`,
  `crates/engine-agent/src/hands.rs`, script host.

**Today.** A hand points, grabs, holds and throws (INP-6). A game whose hands are its main
tool must tell a press from a stroke and a scoop from a poke. Today it reads raw poses each
tick and writes its own recognisers, once per device, outside what a recording guarantees.

**Build.**
1. Engine-written `HandGesture` events, worked out from the recorded hand inputs only (pose,
   grip amount, trigger amount) and from `HandTarget`, so a replay and a lockstep peer see
   the same gestures. Thresholds are integers in the fixed step.
2. A first set, each with a strength, a place and the target kind: press (a palm into a
   surface, with a depth), stroke (along a surface, with a path), poke, pinch, scoop (a
   cupped hand through ground or fluid, with a volume), draw (a line traced on a surface or
   in the air, as points), strike, fan (an open hand swept through the air, with a
   direction), clap, cup (two hands held together), wring (two hands turning against each
   other) and pull apart (two hands on one thing, moving away).
3. Grip bands: the grip amount as named bands (touch, hold, squeeze, crush) with a margin
   between them, so a game maps how hard to what happens without reading a float.
4. Every gesture from every device. A tracked hand makes them by moving. A pad and a mouse
   make them through chords and motions listed in one table that a game may rebind (INP-1),
   so a game written for a headset plays on a screen.
5. A game adds a gesture of its own as data: a short template (a path shape, one hand or
   two, bands) matched by the same code. `input_script` steps perform each gesture, and
   `hand_state` lists the gestures of the last ticks.
6. `HandFeedback` gains a pulse per stage of a gesture, so a press is felt going in.

**Cost.** Two hands and the whole first set: under 0.05 ms a tick. Nothing without a `Hand`.

**Done when.** Each gesture of the first set is made by scripted tracked poses, a scripted
pad and a scripted mouse, and reaches the script under the same name; the recordings replay
to their hashes; a near miss of each (a slow strike, a clap with one hand) does not fire, by
test; a gesture from a game's template fires; the hands scenario and the headset hashes of
INP-6 are unchanged; the hands skill page names them.

**Not in this package.** What a gesture does (dig, pour, push): the game's. Finger spelling
and reading the full shape of a hand. Voice.
