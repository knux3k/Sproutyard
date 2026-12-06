# 0527: Dialogs trap focus and give it back

Date: 2026-12-06. Status: accepted. Roadmap package UI-4. Focuses: modularity; others
unaffected.

## Context

A confirmation or pause dialog must keep a pad player inside it, and when it closes the
player expects focus where it was. Games open and close dialogs in many ways (a script
switching an entity, an operation, a prefab), so the widget module cannot rely on one.

## Decision

1. Component `UiFocusTrap { cancel_action }` marks a panel as a dialog. It is open while the
   panel exists, is interactive and is not off (`Inactive`, decision 0342). Opening is seen
   by the widget tick itself, so any way of showing the panel works.
2. When a dialog opens, each slot pushes `UiFocusReturn { dialog, panel, item }` (its focus at
   that moment) and focus moves to the dialog's first item. Dialogs that open in the same
   tick push in scene id order, so the highest id holds focus.
3. While dialogs are open, focus stays in the newest one: directions, links, tabs and the
   pointer cannot move it out, and invalid focus falls back to the dialog's first item.
4. When a dialog closes, its entry is dropped; if focus was in it (or nowhere), focus goes back
   to the saved place, and to the first focusable item if that is gone. Closing several at
   once restores newest first, so the oldest saved place wins.
5. `cancel` inside a dialog presses `cancel_action` for the tick (as a button's action). The
   dialog does not close itself: the game decides (a script turns the panel off).
6. The open list is part of `UiFocus`, so a save taken with a dialog open restores with it.

## Focuses

Modularity: dialogs are any panel with one more component, shown and hidden the way the game
already does; no new operation. Token use, performance and graphics are unaffected.
