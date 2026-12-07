# Menus without a mouse: focus

For a pad, a keyboard or a handheld. Turn it on with the resource `UiNavigation`; a scene
without it has no focus and draws as before (decisions 0526, 0527).

## Setup

- `UiNavigation` `players`: one entry per player slot, each naming the actions `up`, `down`,
  `left`, `right`, `accept`, `cancel`, `next_tab`, `prev_tab`. The default names are
  `ui.up` ... `ui.prev_tab`; for player 2 use another prefix (`p2.ui.up`). Bind them in the
  action map like any action (`pad:DPadUp`, `key:ArrowUp`, `pad:South` for accept).
- `repeat_delay` and `repeat_interval` (seconds): a held direction moves once, then repeats.
- `slider_steps`: left and right move a focused slider by (max - min) / steps.

## What moves focus

- Directions go to the nearest focusable item of the panel in that direction (buttons,
  toggles, sliders and lists; labels and bars are skipped). Up and down inside a list move
  its selection, and leave it at the first or last row. Left and right on a slider change it.
- `UiFocusLinks` on a panel: `first` (item id focused when focus enters), and `links`
  (`item`, `up`, `down`, `left`, `right` item ids) where geometry picks wrong or to reach
  another panel. Empty names keep the geometry.
- `next_tab` and `prev_tab` go to the next or previous panel by scene id (tab pages).
- `accept` clicks a button (its event and action), flips a toggle, selects a list row.
- The pointer coming onto an item moves player 0's focus there; a resting mouse does not
  pull it back after a pad move.

Focus, pointers and clicks run in the input stage: a script sees a button's action with
`engine.justPressed` in the tick it was pressed, and a pause menu works while `TimeControl`
is paused (its script needs `WhilePaused`).

## Dialogs

`UiFocusTrap` on a panel makes it a dialog: while it is on (no `Inactive`), focus stays in
it; when it goes off, focus returns to where it was. `cancel` presses its `cancel_action`
for one tick, which your script answers by closing the dialog.

## State and checks

Focus is the `UiFocus` resource: per player the panel's scene id and the item's index,
saved, hashed and replayed. A scene may set it to start elsewhere. UiEvents gains a Focus
event (value: the item index) whenever focus moves, for a sound. `ui3d_panels` lists `focus` per
player (panel, item id, open dialogs). The engine repository's example is `ui-focus`.

## Traps

- Directions do not cross panels by geometry: use `next_tab` or a link.
- One ring per panel: when two players focus the same panel, the lower slot's ring shows.
- Buttons on a `UiCanvas` and plain `UiButton` nodes do not take focus.
