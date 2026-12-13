# Containers, more widgets and themes

A whole screen is one panel: containers are items of the same flat `UiContent::items` list
and hold the `children` items after them (each with its own contents). Decision 0532.

## Containers

- `Row {children, gap, padding, align}`: side by side. A child's `span` is its share of the
  width; span 0 takes only the width its text or icon needs. A Spacer with span 1 is
  flexible space: Spacer + two span-0 buttons puts them at the right.
- `Column {children, gap, padding, align}`: stacked. `align` (Stretch, Start, Center,
  End) gives children the full width or their own, placed.
- `Grid {children, columns, gap, padding}`: the panel's flow inside the item.
- `Scroll {children, gap, padding, scroll}`: a column shown in the item's `height`; the wheel,
  the `UiScrollStick` action and pad focus scroll it; children are cut at its edges.
- `Tabs {tabs, selected, children}`: a bar of names over one page per child (usually a
  Column). Only the selected page is laid out and focusable. Next/previous tab with focus
  inside it turns the page.

An item's `height` overrides what its content needs. Nesting stops at 32 levels.

## Widgets

- `Dropdown {options, selected, open}`: opens over what is below; a row chooses. Pad: accept
  opens and closes, up/down choose. Events `open` (1/0) and `select`.
- `Radio {options, selected, columns}`: all options shown; click or arrows choose.
- `Image {image, color}`: an image file or `builtin:<name>` stretched over the item (square
  without a height). `Icon {image, size, color}`: a small square, centred.

Long lists belong in a List (only visible rows exist); a Scroll lays out every child.

## `UiTheme`: style every panel in one place (0533)

Colours (`background`, `text`, `widget`, `hover`, `accent`, `focus`), `focus_width` and
`radius` (shares of the text size), `text_scale`, `font`, and nine-slice skins
`panel_image` / `widget_image` (`image`, `border` share of the image, drawn `thickness` in
text sizes). With it, panels ignore their own colours. It is scene state (it moves hits).

## Check

`ui_layout` warns `ui.panel_overflow` (items past the panel or a container) and
`ui.panel_text_overflow` (a label too wide for its widget) for screen panels; `ui3d_panels`
lists every item's rectangle and value. The engine repository's example is `ui-settings`.
