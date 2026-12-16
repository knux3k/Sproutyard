# Roadmap: user interface (UI)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers: UI 0520 to 0539 (spare 0539). The input packages (INP)
moved to [input.md](input.md) on 2026-12-11, unchanged, before this page reached the size
limit (decision 0334).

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

## UI-1 Real fonts for screen text

- Status (UI-1): done 2026-12-02, PR 137, level usable
- Proof (UI-1): `examples/ui-fonts.scene.json` (hash b8ddefd5, 60 ticks) matches `examples/reference/ui-fonts.png` at 12 to 48 px (`font_text_matches_its_reference`); `ui.png` and every other reference unchanged; `text::tests` pin line breaks, alignment, fallback, kerning, atlas bound; `observe_text_reports_lines_and_overflow`; `font_text_budgets` 0.09 ms for 2,000 glyphs (budget 0.5); `packaged_licences_carry_the_font_licence`. Cloud Linux, lavapipe, 4 cores.
- Unchecked (UI-1): a high-density screen (desktop GPU: OWN-1); Windows image (CI); world UI still bakes its own fixed atlas (UI-3).
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: every UI package, L10N-1.
- Decisions: 0520, 0521.
- Touches: `crates/engine-core/src/ui.rs`, the UI part of
  `crates/engine-render/src/renderer.rs` (move new code to a new file),
  `crates/engine-assets/src/sdf.rs` (the shared atlas code, moved there from the world UI
  module).

**Why.** Screen text is a 5 by 7 pixel font with capitals only
(`crates/engine-assets/src/font.rs`). No shipped game can use it for more than a debug
readout, and no language beyond basic English fits.

**Today.** `UiText { text, size, color }` draws that font. The optional world UI module
bakes a distance-field atlas from a font file (`UiFontConfig`), but ships no font and is off
by default.

**Build.**
1. New optional component `UiTextStyle { font, align, wrap, line_height, outline, shadow }`
   beside `UiText`, and a resource `UiFontDefault { font }` that styles every `UiText`
   without one. Absent both: the bitmap font, unchanged.
2. Fonts are TrueType or OpenType files beside the scene, or `builtin:sans` and
   `builtin:mono`: two fonts with a licence that allows embedding (CC0 or the open font
   licence; record it in the decision and in the licence list the packager writes).
3. A distance-field glyph atlas shared by screen and world text, baked on demand per font
   and character range, bounded in size, with kerning. Lower case, Latin with accents,
   Greek and Cyrillic at least; a missing glyph falls back to the next font, then a box.
4. Wrapping to the node width, alignment, and a measured size the layout can use.

**Done when.** Reference images at three text sizes (crisp at each); wrapped and aligned
paragraphs match pinned line breaks; `examples/reference/ui.png` is unchanged; drawing 2,000
glyphs meets a stated budget; the font licence is in packaged games' notices; the scene
skill updated.

## UI-2 UI that fits any window

- Status (UI-2): done 2026-12-02, PR 155, level usable
- Proof (UI-2): `examples/ui-scale.scene.json` (hash d46f015b, 60 ticks) matches six references `ui-scale-{320,640,960}[-player].png` (`scaled_ui_matches_its_references`); `cargo test -p engine-agent --test ui_layout` (same relative layout at three sizes and player 1.25, planted overflow/overlap/cut-off reported, answer under 2.4 KB); `clicks_follow_the_player_scale_and_turned_buttons`; `ui.png`, drift hash unchanged; stability mode `render-ui-scale`. Cloud Linux, lavapipe.
- Unchecked (UI-2): `--ui-scale` and clicks on turned buttons in a real window (OWN-4); world canvases ignore `UiRotate` and the player scale until UI-3.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none now: decision 0322 (pull request 120, `ScreenUiScale`) and UI-1 are on main.
- Decisions: 0522, 0523.
- Touches: `crates/engine-core/src/ui.rs` (`layout`, `hit`), UI extraction, the window's
  click test, a new agent operation.

**Why.** `UiNode` is placed in screen pixels. A layout made at one window size is tiny on a
large screen and cut off on a small one. Scaling from a reference size is on main, added
outside the roadmap: resource `ScreenUiScale { reference, mode, match_height }`, decision
0322, pull request 120. This package builds on it and adds no second scale resource.

**Build.**
1. A player's own UI scale that multiplies the factor of `ScreenUiScale`, with a lower and
   an upper limit so text stays readable. It is presentation: never in the state hash,
   filled by the host (SHP-1 stores it).
2. New optional component `UiRotate { degrees, pivot }`.
3. Operation `ui_layout`: for a scene or session and a list of window sizes, the resolved
   rectangle of every node (paged), plus warnings: text that overflows its node, a node
   outside the window, two buttons that overlap. It lays out with the public helpers of
   decision 0322, so it reports what the renderer draws.

**Done when.** One example UI gives the same relative layout in reference images at three
window sizes, with and without a player's scale; clicks hit the scaled and rotated
rectangles; `ui_layout` reports a planted overflow and overlap; scenes without
`ScreenUiScale` are unchanged.

## UI-3 Panels and widgets on the screen

- Status (UI-3): done 2026-12-03, PR 175, level usable, OWN-4 pending
- Proof (UI-3): `examples/ui-panels.scene.json` (hash 630646fc, 60 ticks) matches `examples/reference/ui-panels.png`, one panel in the world and on the screen; `cargo test -p engine-ui3d --test screen` (pinned rectangles, same quads, screen and world drags give the same slider value, saved, hashed, recording replays); stability `render-ui-panels` long run; drift hash and `ui.png` unchanged; lean build in CI. Cloud Linux, lavapipe.
- Unchecked (UI-3): mouse drags and wheel on a screen panel in a real window (OWN-4); Windows image (CI); panels on world canvases are not drawn; no hover without a press.
- Tier: Opus. Size: M. Wave: 1.
- Needs: UI-1, UI-2.
- Decisions: 0524, 0525.
- Touches: `crates/engine-ui3d/src/` (`components.rs`, `layout.rs`, `module.rs`), the
  agent's default features, core UI.

**Why.** Labels, buttons, toggles, sliders, bars and lists exist, but only as panels in the
3D world, in a module that is off by default. A screen menu is hand-placed rectangles.

**Today.** `UiPanel` and `UiContent` with `UiWidget::{Label, Button, Toggle, Slider, Progress,
List, Spacer}` are laid out by `crates/engine-ui3d/src/layout.rs`. `UiOnCanvas` already
lets screen nodes draw on a world canvas (decision 0202).

**Build.** One widget model for both: a panel placed by a `UiNode` draws on the screen with
the same layout, values and events as in the world. The widget module becomes part of the
default build (keep a cargo feature to leave it out); world placement stays an optional
part. Pointer presses on screen panels come from the recorded pointer (INP-2) or, until
then, from the window's click test.

**Done when.** The same panel data gives matching layouts on screen and on a world panel
(pinned rectangles); slider and list values are saved and hashed in both; the generated
reference docs list the widget types; a lean build without the feature still passes CI.

## UI-4 Focus and navigation without a mouse

- Status (UI-4): done 2026-12-06, PR 210, level usable, OWN-8 pending
- Proof (UI-4): `cargo test -p engine-ui3d --test focus` (pad-only walk of `examples/ui-focus.scene.json` moves a slider, held repeat, tabs; save and restore mid-repeat same hash; dialog traps and returns focus; hover moves focus) matches `examples/reference/ui-focus.png` (hash 9519f9b9, 60 ticks); stability `render-ui-focus` with random input; drift hash, `ui.png` and `ui-panels` hash 630646fc unchanged. Cloud Linux, lavapipe.
- Unchecked (UI-4): a real pad and keyboard in a window (OWN-8); Windows image (CI); directions across panels by geometry; focus on canvas buttons.
- Tier: Opus. Size: M. Wave: 1.
- Needs: UI-3.
- Decisions: 0526, 0527.
- Touches: the widget module, input actions.

**Why.** A menu must work with a gamepad or keyboard alone: handhelds, living-room play
and accessibility all need it.

**Build.** Focus is simulation state (per player slot): one focused widget, moved by named
actions (up, down, left, right, accept, cancel, next and previous tab; names set in a
resource), with neighbours found from geometry and explicit overrides. Hover from the
pointer moves focus. Panels can trap focus (a dialog) and restore it when closed. Held
directions repeat at a set rate.

**Done when.** A scripted-input test walks a settings screen with only pad actions and
changes a slider; focus survives save and restore; a dialog returns focus where it was.

## UI-5 Text tokens, value binding and UI preview

- Status (UI-5): done 2026-12-16, PR 361, level usable, OWN-4 pending
- Proof (UI-5): `cargo test -p engine-ui3d --test bind` (HUD text `SCORE 000042 HP 80`; slider drag writes `GameState`, replays and restores to one hash; toggle, progress bound to a component; setting request; bad `to` refused), `cargo test -p engine-core --lib tokens`, `SPROUTYARD_REQUIRE_GPU=1 cargo test -p engine-agent --test ui_preview` (same call, same PNG hashes; overflow warning); decisions 0528, 0529. Pending parts (0539): `-p engine-ui3d --test bind` (panel labels draw `{state:..}` and `{t:..}`, scene keeps the tokens, language and no language hash the same; a slider bound to `setting:` shows the player's value, hash the same), `-p engine-ui3d --lib shown`. Cloud Linux, lavapipe.
- Unchecked (UI-5): a person dragging a bound slider in a window (OWN-4); a real window showing a slider at the player's setting after the host answers (OWN-4); only numbers and switches show (a choice setting keeps the widget's own value).
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: UI-3, CORE-4, CORE-5 (`GameState`).
- Decisions: 0528, 0529, 0539.
- Touches: the widget module, UI extraction, an agent operation.

**Build.**
1. Tokens in any UI text, resolved at draw: `{state:<key>}` from `GameState`,
   `{c:<entity>.<Component>.<field>}`, and the presentation tokens of the area rules. Number
   formats (`{state:score|000000}`).
2. New optional component `UiBind` ties a widget's value to a `GameState` key, a component
   field or a player setting, both ways.
3. A menu or HUD is a prefab of UI entities (CORE-4). Operation `ui_preview` draws a UI
   prefab alone at given window sizes to PNG files and returns `ui_layout` numbers.

**Done when.** A HUD shows score and health with no script; a bound slider changes a
`GameState` value in a scenario test; `ui_preview` output is deterministic.

## UI-6 Menus kit

- Status (UI-6): done 2026-12-06, PR 222, level usable, OWN-4 pending
- Proof (UI-6): `cargo test -p engine-cli --test kits` (kit in a new project, its 3 tests pass: pad-only settings pass, pad-only play, pause, save and quit pass, title image; `SPROUTYARD_REQUIRE_GPU=1`, lavapipe); stability mode `kit-menus`; decision 0530. Cloud Linux.
- Unchecked (UI-6): real pad, keyboard and mouse with a person (OWN-4); host answers (rebind, save rows) are events only in tests; credits lines are typed in the prefab. Templates: both starters use the title and pause menus (decision 0717; `cargo test -p engine-cli --test starter`, 8 tests, a made game passes its title, pause, autopilot and idle tests); the pause menu is untried on a real pad and the controls page is a rewrite for each template.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: UI-3, UI-4, UI-10, CORE-1, CORE-4, SCR-1, SCR-2, AI-5; settings screens need SHP-1 and
  INP-1; the save slot screen needs SCR-7. The settings screen carries the player's UI
  scale, which takes `SHP-1 settings menu pending` off UI-2's status line.
- Decisions: 0530.
- Touches: the kits folder defined by AI-5.

**Build.** Ready prefabs and scripts: title screen, pause menu, settings (video, sound,
controls with rebinding, language, accessibility), save slots, confirm dialog, credits, and
a loading card. Themed in one place, usable with pad, keyboard or mouse, each with a
scenario test.

**Done when.** `kit_add` puts each into a fresh project and its test passes; both starter
templates use the title and pause menus; a full pass by pad only is a scripted test.

## UI-7 Motion and HUD helpers

- Status (UI-7): done 2026-12-10, PR 333, level usable, OWN-4 pending, OWN-8 pending
- Proof (UI-7): `cargo test -p engine-ui3d --test motion` (11 tests: transitions turn round without a jump and set `Inactive` when hidden, also while paused; a dragged slot moves across panels, swaps within one, empty sources and drops on nothing do nothing, replays to the same hash; tooltip after its delay; stick scroll with dead zone; `UiFaceAxis` about world and entity axes; the followed bar's centroid is within 1.5 px of the projected point and matches `tests/reference/ui-motion-a.png` and `-b.png` from two camera positions); `engine-core` unit tests of the easing maths; drift hash and `ui-panels` hash unchanged. Cloud Linux, lavapipe.
- Unchecked (UI-7): a real mouse drag, wheel and stick in a window (OWN-4, OWN-8); slots take no pad focus; followed nodes are not in `ui_layout` and ignore clicks; tooltips are pointer only; Windows image (CI).
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: UI-3, CORE-7.
- Decisions: 0531, 0536, 0537, 0538.
- Touches: the widget module, UI extraction.

**Build.** Show and hide transitions (fade, slide, scale) from tweens; drag and drop
between slots; tooltips; `UiFollow { target, offset }` that keeps a screen node over a world
entity at draw time; a facing option for world panels around a local up axis; scrolling by
wheel and stick.

**Done when.** Each has a pixel or rectangle test; a dragged item changes slots in a
scripted test; a followed health bar stays over its entity in reference images from two
camera positions.

## UI-8 Containers, more widgets and themes

- Status (UI-8): done 2026-12-11, PR 386, level usable, OWN-4 pending, OWN-8 pending
- Proof (UI-8): `cargo test -p engine-ui3d --test settings` (`ui-settings` scene, only containers: pinned layout; pointer and pad drive tabs, radio, dropdown, scroll; restore hash; `ui-settings.png`, re-themed `ui-settings-theme.png`; 10,000-row list ~2 ms a tick in debug, budget 4); `-p engine-agent --test ui_layout` (no warnings at three sizes, planted ones caught); stability `render-ui-settings`; old hashes and references kept. Cloud Linux, lavapipe.
- Unchecked (UI-8): real mouse, wheel, pad (OWN-4, OWN-8); images on a hardware GPU (OWN-1); dropdowns past a canvas edge; a 10,000-child `Scroll` takes 19 ms a move in debug.
- Tier: Opus. Size: M. Wave: 1.
- Needs: UI-3; TWO-2 for nine-slice images in the theme.
- Decisions: 0532, 0533.
- Touches: the widget module.

**Build.** Row, column and grid containers with padding, gap, alignment and stretch; a
scroll area; widgets `Dropdown`, `Tabs`, `Radio`, `Image`, `Icon`; a `UiTheme` resource
(colours, fonts, corner radius, nine-slice images from TWO-2, focus look) applied to all
widgets, so an agent styles a game in one place. Long lists draw only visible rows.

**Done when.** A settings screen built only from containers passes `ui_layout` at three
sizes with no warnings; changing `UiTheme` restyles it in a reference image; a 10,000-row
list meets a budget.

## UI-9 World canvases catch up with the screen

- Status (UI-9): done 2026-12-11, PR 359, level usable, OWN-4 pending
- Proof (UI-9): `cargo test -p engine-ui3d --test canvas` (`ui-panels`' panel on a canvas gives the same events and values as on the screen; hover without press; turned nodes and player scale; paused canvas answers a press, a `WhilePaused` world panel follows its anchor) matches `examples/reference/ui-canvas.png`; `--test focus` `a_pad_alone_walks_the_same_menu_on_a_world_canvas`; stability `render-ui-canvas`; drift hash, `ui-panels` and `ui-focus` references unchanged. Cloud Linux, lavapipe.
- Unchecked (UI-9): a real headset (OWN-4); slot drag-and-drop, images and transitions on canvases; anchors on canvas entities.
- Tier: Opus. Size: M. Wave: 2.
- Needs: UI-3, UI-4. Unlocks: a pause menu in a headset, UI-6's menus on a world canvas.
- Decisions: 0534.
- Touches: `crates/engine-ui3d/src/` (`canvas.rs`, `module.rs`, `focus.rs`).

**Why.** UI-2, UI-3 and UI-4 built scaling, screen panels and focus, and each left the
world canvas behind (their `Unchecked` lines): a screen panel marked `UiOnCanvas` is not
drawn on its canvas, canvases ignore `UiRotate` and the player's scale, canvas buttons
take no focus, and nothing hovers without a press. CORE-1 left world panels frozen while
the game is paused, so a headset game has no pause menu. A menu built for the screen
(UI-6) should work on a wall or a wrist unchanged (second plan refresh, decision 0332).

**Build.** One path for both: a panel that joins a canvas is laid out, drawn and sent
pointer, touch and focus events by the code the screen uses, not a copy of it. A pointer
ray hovers without a press. A world panel or canvas on a `WhilePaused` entity keeps
running while the game is paused. The player's scale applies on a canvas, or the decision
says why not.

**Done when.** UI-3's example panel on a canvas matches a reference image and gives the
same events as on the screen for the same recorded input; UI-4's pad-only pass runs on a
canvas menu; a paused scene with a `WhilePaused` world panel answers a press; a scene
without canvases keeps its hashes, images and allocation counts; a stability mode.

## UI-10 Widget input in the input stage

- Status (UI-10): done 2026-12-06, PR 223, level usable
- Proof (UI-10): `cargo test -p engine-ui3d --test input_stage` (a system in `Stage::Script` sees a button's action just pressed in the tick of the pad accept and of the mouse release; a paused game walks focus and presses a button; two paused runs hash the same); all engine-ui3d tests; `ui-panels` 630646fc and `ui-focus` 9519f9b9 (60 ticks) and the drift hash unchanged. Cloud Linux.
- Unchecked (UI-10): a real pause menu by pad in a window (OWN-8); paused world panels still do not follow anchors (UI-9).
- Tier: Opus. Size: S. Wave: 1.
- Needs: UI-3, UI-4, CORE-1. Unlocks: UI-6.
- Decisions: 0535.
- Touches: `crates/engine-ui3d/src/module.rs`.

**Why.** UI-6 found that widget input ran in `Stage::Logic`: a button's action was pressed
after scripts ran and let go before they ran again, so a menu script never saw it, and
nothing moved focus while `TimeControl` paused the game (split from UI-6, decision 0535).

**Build.** Pointers, clicks and focus run in `Stage::Input` after `InputApplied`; anchors and
facing stay in `Stage::Logic`.

**Done when.** A script-stage check sees a button's action in the tick it was pressed, by pad
and by mouse; a paused game moves focus and presses buttons; no pinned hash or reference
changes.

**Later.** Inline styles and icons inside one text, right-to-left and joined scripts (with
L10N-2), an on-screen keyboard.
