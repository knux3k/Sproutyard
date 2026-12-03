# 0525: Presses on screen panels are recorded actions

Date: 2026-12-03. Status: accepted. Focuses: modularity and token use; performance checked.

## Context

A world panel takes presses from `UiPointers`, rays and fingertips that the simulation
derives from recorded poses. A screen panel is pressed with the mouse. Pointer position is
not recorded input yet (INP-2), and the area rule says anything the simulation reads from a
device arrives as a recorded input event, or replays and lockstep peers diverge. Slider and
list values are scene state, so a press that changes them must replay exactly.

## Decision

1. The window's click test sets five directly set actions (`marionette_core::ui_screen`):
   `ui.screen.node` (scene id of the panel), `ui.screen.x` and `ui.screen.y` (the point as
   fractions of the node's unturned rectangle), `ui.screen.down` (1 held, 0 let go) and
   `ui.screen.scroll` (wheel rows for one tick). Actions are recorded, so recordings and
   crash reports replay the presses. Fractions of the node do not depend on the window size
   or the player's UI scale, so the same recording gives the same values anywhere.
2. Left press: the top-most of the screen panels and `UiButton`s under the cursor takes it
   (layer, then scene id); while held, cursor moves update x and y; release sets down to 0;
   losing focus releases. The wheel over a panel scrolls it. Logic in
   `marionette-render/src/screen_pointer.rs`, a few calls in the window loop.
3. The widget module turns the actions into one more pointer (`SCREEN_POINTER`, id
   `u32::MAX`) and runs the same interaction code as for world pointers (`interact` in
   `module.rs`): grabs, slider drags off the panel, clicks only on release over the same
   item, list scroll and selection, button actions, `UiEvents`.
4. Agents press screen panels with `ui3d_point`'s `screen` field (`node`, `at` in panel
   meters as `ui3d_panels` lists them, `pressed`, `scroll`), which queues the same actions.
   `ui3d_panels` says which panels are `on_screen`.

## Rejected

- Writing a screen pointer into `UiPointers` from the window: not recorded, so a replay
  would lose every slider drag.
- Recording window pixels: a replay in another window size would hit other items.
- Waiting for INP-2: the package names the window's click test as the way until then.

## Consequences

Scene ids above 2^24 cannot be named exactly by an action value and take no screen presses.
There is no hover highlight on screen panels without a press (it would record every mouse
move); UI-4 and INP-2 can derive hover from the recorded pointer. Once INP-2 lands, the
window can keep these actions or the module can derive them from `axis:PointerX/Y`.
