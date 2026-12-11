# 0534: World canvases share the screen's path

Date: 2026-12-11. Status: accepted. Roadmap package UI-9. Extends 0202 (world canvases), 0522
(player scale), 0523 (`UiRotate`), 0524 and 0525 (screen panels), 0526 (focus).
Focuses: modularity, graphics; token use and performance unaffected.

## Context

UI-2, UI-3 and UI-4 left the world canvas behind: a widget panel marked `UiOnCanvas` was drawn
nowhere (the screen skips it, the world draws only panels without a `UiNode`), canvas nodes
ignored `UiRotate` and the player's scale, canvas panels took no focus, and a world pointer did
nothing on a canvas until it pressed.

## Decision

1. A canvas is a screen of `pixels` size. Its nodes and panels are laid out with the screen's
   functions (`layout_scaled`, `UiClip::rect_scaled`, `UiRotate::turn`) and the screen's factor
   `screen_factor(ScreenUiScale, UiPlayerScale, pixels)`: exactly 1 with neither resource, so
   a canvas without them draws as before. The player's scale applies on a canvas, because a
   player who needs bigger text needs it in a headset as well.
2. A widget panel with `UiNode` + `UiOnCanvas` is built as the screen builds it
   (`screen::drawing`, one function for both), placed by `engine_core::ui_screen::place_quad`
   (the renderer's screen panel placement, moved to core and used by both), and picked by
   `ui_screen::pick` and `fraction_on` (the window's mouse test, split out of `pointer_at` and
   `pointer_on`). A world pointer on it becomes the same panel point the screen pointer gives
   (`screen::panel_point`) and goes through the same `interact`, so hover without a press,
   presses, slider drags, scrolls and clicks give the same events and values. Canvas panels
   join the focus pass, so a pad walks a canvas menu as it walks the screen.
3. Nodes and panels on a canvas draw in screen order (layer, then scene id) and the top-most
   takes the pointer, as the window decides between a panel and a `UiButton`.
4. A world pointer coming onto a canvas `UiButton` gives one `UiEventKind::Hover` event
   (panel: the canvas, item: the action, value: the button's scene id): the canvas form of the
   window's `pointer.hover`. A new enum variant; nothing changes for existing events.
5. The canvas edge cuts unturned nodes and panels, as a window's edge cuts the screen, so a
   node scaled past the canvas is not drawn in the world beside it. A turned node keeps only
   its own clip.
6. Paused games: pointers, clicks and focus already run in `Stage::Input` (0535), so a canvas
   or world panel answers a press while paused. Following anchors and facing for `WhilePaused`
   panels is CORE-11's live pass (0357), checked here on a paused canvas scene; this package
   adds no second copy.

Not chosen: drawing canvas panels in the screen renderer into a texture shown in the world
(render-to-texture): one more pass per canvas, blurry text at an angle, and pointer hits would
still need the same mapping. Copying the panel code into the canvas module: two paths to keep
alike, which is what the package removes.

Every pinned hash and reference stays: the drift hash, `ui.png`, `ui-panels` 630646fc and
`ui-focus` 9519f9b9; scenes without canvases take the same idle path (no allocation).

## Focuses

Modularity: one menu (`UiNode` + panel) runs on a screen, a wall or a wrist unchanged.
Graphics: canvas text stays a distance field at any angle; turned nodes and scale match the
screen. Performance: the canvas work runs only for canvases that exist; placement per quad is
the same arithmetic as before. Token use: no new component or operation to learn.

Not covered: slot drag-and-drop between canvas panels, `UiImage` and transitions
(`UiMotion`) on canvases, anchors on a canvas entity.
