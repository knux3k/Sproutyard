# 0536: Slots with drag and drop between panels

Date: 2026-12-10. Status: accepted. Roadmap package UI-7.
Focuses: modularity; token use (one widget instead of a script per inventory).

## Context

Inventories, hotbars and loadouts are grids of cells that hold a name and move by dragging.
The widget model had buttons and lists only.

## Decision

1. A new widget `UiWidget::Slots { slots, columns, selected }`: `slots[i]` is what slot `i`
   holds (empty text: empty), laid out in square cells `columns` across. Added to both the
   world and the screen model together (the area rule), with the doc line of
   `UiContent::items` and the `ui3d_panels` kind `slots`.
2. A press on a slot picks it up (`Drag` in the runtime, not saved). While the pointer is
   down the slot is drawn lifted, the slot under the pointer lit, and the name carried at
   the pointer. The held pointer stays grabbed by its panel (so a drag may leave it), but
   the drop target is found among all panels with the same hit test pointers use.
3. On release over a slot of any panel: over another slot with something in the source, the
   names move (a swap when the target holds something); over the source slot itself it is a
   click and selects it; anywhere else nothing happens. An empty source carries nothing.
4. Events: `UiEventKind::Drag` (the slot it left) then `Drop` (the slot it landed in), both
   with `value` the slot index, and `Select` for a click. The change is in `UiContent`, so it
   is saved, hashed and replayed with the recorded pointer.
5. Slots take no pad focus yet (focus walks buttons, toggles, sliders, lists): a pad
   inventory needs "pick up" and "put down" actions, which this does not invent.

## Focuses

Modularity: a script reacts to two events or reads the slots. Performance: the cell
rectangles are arithmetic, a grid of a thousand slots is one item.
