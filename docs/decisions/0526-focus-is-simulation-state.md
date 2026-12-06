# 0526: Focus is simulation state, moved by named actions

Date: 2026-12-06. Status: accepted. Roadmap package UI-4. Focuses: modularity and token use;
performance and graphics checked.

## Context

Widget panels (decisions 0200, 0524) took only pointers. A menu must also work with a pad or
keyboard alone: handhelds, living-room play and accessibility need it. Focus decides what a
press does, so a replay or a lockstep peer must see the same focus as the player did.

## Decision

1. Opt-in resource `UiNavigation`: one `UiNavActions` per player slot naming the actions
   `up`, `down`, `left`, `right`, `accept`, `cancel`, `next_tab`, `prev_tab` (default
   `ui.up` ... `ui.prev_tab`), plus `repeat_delay`, `repeat_interval` and `slider_steps`.
   Bindings stay in the action map, so key choices never enter the hash; the actions do, as
   recorded input. Without the resource nothing below runs and no pixel changes.
2. Focus is the resource `UiFocus`: per slot the focused panel's scene id and item index, the
   held direction and its time, the item the pointer was last on, and the open dialogs
   (0527). Plain numbers, saved, hashed, restored. A scene may author it to start focus.
3. It runs inside the widget tick after the pointers, in slot order, so a press and a pad move
   in one tick always act in the same order. Buttons, toggles, sliders and lists take focus;
   labels, bars and spacers do not; neither do items cut off below the panel.
4. Neighbours: the panel's `UiFocusLinks` first (`first` item and per-item `up/down/left/
   right` by item id, same panel first, then other panels by scene id), else the nearest
   focusable item of the same panel in that direction, scored as distance along the
   direction plus twice the sideways distance (ties: lower item index). Directions do not
   cross panels by geometry, because world and screen panels share no plane; `next_tab` and
   `prev_tab` cycle panels by scene id, and links reach any panel.
5. Inside a widget: left and right step a slider; up and down move a list's selection
   (scrolling it into view) and leave the list at either end; `accept` clicks a button (event
   and action, as a click), flips a toggle, selects a list row. A held direction moves on the
   press, at `repeat_delay`, then every `repeat_interval` (at most once per tick).
6. The pointer moves slot 0's focus only when the item under it changes; the last item is part
   of the slot, so a restored run decides the same way and a resting mouse does not undo pad
   moves.
7. Drawing: the focused item is drawn hot and framed by a ring in the panel's `accent` colour,
   just outside its rectangle (layer 1, never over the widget). One ring per panel, the lowest
   slot's. `UiEvents` gains `Focus` (value: item index) for sounds; focus events and widget
   changes from navigation carry pointer id `u32::MAX - 1 - slot`.
8. `ui3d_panels` lists `focus` per player (panel, item id, dialogs).

## Focuses

- Modularity: all in the widget module (`marionette-ui3d/src/focus.rs`), one call from its
  tick; no core or renderer change.
- Tokens: one skill page (`focus.md`); `ui3d_panels` grows by about 80 bytes per player.
- Performance: nothing runs without `UiNavigation`; with it, layouts are the cached ones and
  the resource is written only when focus changed. Debug stability run: tick p99 0.5 ms.
- Graphics: four quads per focused panel; reference `examples/reference/ui-focus.png`.

## Not done

Directions across panels by geometry; focus on `UiCanvas` buttons and plain `UiButton` nodes;
one ring per player on a shared panel.
