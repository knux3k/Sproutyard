# Motion and HUD helpers

Show and hide, a bar over a world entity, slots you drag, tooltips, stick scrolling, panels
that stand on another up axis (decisions 0531, 0536 to 0538). All of it is optional: a scene
without these components draws as before.

## Show and hide: `UiTransition`

On a screen node (`UiNode`) or a widget panel. Set `shown` true or false (a script, an
operation); the engine plays `ticks` ticks of `easing` (the tween names, `CubicOut`, `BackOut`
...) and turns round from where it is if you flip it mid-way. Per progress: `fade` fades the
alpha, `slide` is the offset in layout pixels while hidden, `scale` the size factor while
hidden (1: none). Author `heading` equal to `shown` to start there; different starts the
animation at once. While fully hidden the entity is `Inactive` (nothing draws, clicks or
focuses it) unless `inactive_when_hidden` is false. It counts every tick, paused or not, so a
pause menu can fade in. `since` and `from` are state: leave them.

## A bar over an entity: `UiFollow`

`UiFollow { target, offset, world_offset }` on a `UiNode` with a `UiRect`, `UiImage`, `UiText`
or panel: its centre goes to the target's place on the screen, then `offset` layout pixels
(y down). `world_offset` is metres in world axes (above the head). Worked out at draw time
from the interpolated place, so it never lags; not drawn behind the camera or when the target
is missing or off. Clicks use the node's own anchor, so use it for marks, not buttons.

## Slots: `UiWidget::Slots`

`{slots: ["AXE","","GEM"], columns: 3, selected: -1}`: square cells, a name per slot, empty
for none. Press a held slot and release over another slot of any panel: it moves, or the two
swap. Events: `Drag` (slot it left) and `Drop` (slot it landed in, `value` the index), in the
same tick; a click selects (`Select`). Nothing else changes: your script reacts to the
events or reads the slots. Slots do not take pad focus.

## Tooltips: `UiTooltips`

`{delay, tips: [{item, slot, text}]}` on a panel. After `delay` ticks of a pointer resting on
an item (or a slot) its text shows under it; `slot` -1 is the whole item, used by any slot
without its own. A press or a move ends it. Pointers only.

## Scrolling: wheel and stick

A pointer's wheel scrolls a `List` under it (already). The resource `UiScrollStick`
`{action, rows_per_second, deadzone}` (defaults `ui.scroll`, 12, 0.2) scrolls the list player
0's focus is on, else the one a pointer is over, from an axis action you bind to a stick.

## A panel on another up axis: `UiFaceAxis`

With `face` `Yaw` or `Camera`: `{axis, from}` is the up direction in world axes, or in the
axes of the entity with scene id `from` (a character on a round world). Without it up is +Y.

## Check

`ui_layout` does not know followed nodes or transitions' end state: take `observe_screenshot`
or `sproutyard screenshot`. Slots show in `ui3d_panels` as kind `slots`.
