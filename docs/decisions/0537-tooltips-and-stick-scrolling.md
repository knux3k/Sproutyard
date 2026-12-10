# 0537: Tooltips and stick scrolling

Date: 2026-12-10. Status: accepted. Roadmap package UI-7.
Focuses: modularity; graphics (drawn as panel quads, crisp text).

## Context

Items need a hover hint, and a list should scroll from a stick, not only a wheel.

## Decision

1. **`UiTooltips { delay, tips: [{item, slot, text}] }`** is a component of a panel, so
   `UiItem` keeps its fields. After a pointer has rested on an item (or slot) for `delay`
   ticks, its text is drawn under it as extra quads of the panel's own mesh (layers above
   every widget), so the same code draws it in the world and on the screen. A press or a
   move to another item ends it. The rest counter is runtime state, not saved, not hashed.
   Pointers only; a focused item shows none.
2. **`UiScrollStick { action, rows_per_second, deadzone }`**: an axis action (recorded input
   like any action) scrolls the list player 0's focus is on, else the list under a pointer,
   by the deflection above the dead zone, rescaled to full. The wheel already scrolled the
   list under a ray or the screen pointer. Events: `Scroll` with pointer id `u32::MAX - 1`.

## Focuses

Modularity: both are optional; scenes without them are unchanged. Performance: one hash of
the overlay text in the cache key.
