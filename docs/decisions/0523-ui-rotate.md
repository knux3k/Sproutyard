# 0523: `UiRotate`, turned screen UI nodes

Date: 2026-12-02. Status: accepted. Focuses: graphics; performance and modularity checked.

## Context

UI-2 asks for an optional component that turns a screen node: badges, dials, tilted labels.
`UiNode` keeps its fields, so the turn is a new component beside it.

## Decision

1. Component `UiRotate { degrees, pivot }`: positive degrees turn clockwise on screen (y
   points down, as in CSS); `pivot` is a point as a fraction of the node's size, (0.5, 0.5)
   its centre. Layout (anchor, offset, size) does not change, so neighbours do not move.
2. Drawing: a turned node is built as before (quads, clipping, bitmap or font text), then its
   vertices are turned about the pivot (`Turn::apply`). The `UiClip` is applied in the node's
   own unturned frame, so the clip turns with it. Zero degrees takes the exact old path.
3. Clicks: `hit_turned` turns the point back into the node's frame (`Turn::undo`) and tests
   the rectangle and clip there; the window's `button_at` uses it, so a click hits what is
   drawn. `ui_layout` reports the turned bounds and tests overlaps on the turned shapes.
4. `Turn { cx, cy, cos, sin }` is a plain struct worked out once per node and frame: four
   multiplies per vertex, no allocation.

## Rejected

- Clipping the turned shape against an unturned clip: it needs polygon clipping for every
  quad and a different click test; a turned node inside a scrolling list is rare.
- A full 2D transform (scale, skew) on UI nodes: no package needs it yet, and size already
  comes from the node.

## Consequences

World canvases (`UiOnCanvas`, the `ui3d` module) ignore `UiRotate` until screen and world UI
share one model (UI-3). Pixel snapping of bitmap text does not apply along a turned line, so
turned small bitmap text looks softer.
