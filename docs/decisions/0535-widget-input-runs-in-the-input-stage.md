# 0535: Widget input runs in the input stage

Date: 2026-12-06. Status: accepted. Roadmap package UI-10. Amends the timing part of 0201.
Focuses: modularity; others unaffected.

## Context

The widget module stepped pointers, clicks and focus in `Stage::Logic` (decision 0201). Two
things broke for a menu built from widget panels (found by UI-6):

1. A button's action was pressed late in tick N, after scripts had run, and the next tick's
   input stage let it go before scripts ran again. Scripts saw `ui.accept` but never the
   button's action (`menu.new`), so a menu could not answer its own buttons.
2. `Stage::Logic` stops while `TimeControl.paused` (decision 0340). Focus could not move and
   buttons could not press in a pause menu.

## Decision

1. The module has two systems. `ui_step` (pointers, clicks, focus, `UiEvents`) runs in
   `Stage::Input` after `InputApplied`, chained after `canvas_taps`, so this tick's recorded
   actions (pad, screen pointer) are in `ActionState` and a pressed button's action is there
   before `Stage::Script`. The input module lets it go on the next tick, as before. It runs
   while paused, because `Stage::Input` always runs.
2. `ui_place` (anchors and facing) stays in `Stage::Logic`: panels follow what scripts and
   game systems moved in the same tick, and they stop with the game while paused. Pointers
   therefore hit panels where the last tick left them, which is where they were drawn.
3. `UiEvents` are now filled before scripts in the same tick (they used to be read a tick
   late). Script changes to `UiContent`, `Off` or `UiFocus` are seen by the next tick's step.
4. Canvas taps keep their one-tick delay (they act as a mouse click on a screen button).
   Anchored world panels in a paused headset game stay frozen: that is UI-9's.

Every pinned hash and reference stays: `ui-panels` 630646fc and `ui-focus` 9519f9b9 at 60
ticks, the drift hash, `ui.png`. No component or resource changed.

## Focuses

Modularity: a menu's script answers its own buttons with `engine.justPressed`, in the same
tick, paused or not, with no extra component. Token use, performance (the same work, moved)
and graphics are unaffected.
