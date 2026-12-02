# 0322: Screen UI scaled with the window

Date: 2026-12-01. Status: accepted. Focus 1 (modularity), focus 4 (graphics).

## Context

Screen UI nodes (`UiNode`) are placed in window pixels. A HUD or menu laid out for one window
size is tiny on a large window and runs off a small one; the game cannot fix this itself because
a tick does not know the window size (and must not: headless runs and hashes would depend on it).
Engines ported from usually scale a whole canvas from a reference resolution (Unity's
CanvasScaler "Scale With Screen Size").

## Decision

`marionette_core::ui::ScreenUiScale { reference, mode, match_height }` (a resource). With it,
node offsets, sizes, clips and text sizes are in pixels of the reference screen: the renderer
multiplies them by a factor from the target size and lays anchors out on the scaled screen
(`w / k` x `h / k`), so anchored nodes stay at their edges. The factor follows Unity's match
modes (`UiScaleMode`): `MatchWidthOrHeight` blends the width and height ratios on a log scale by
`match_height`; `Expand` takes the smaller ratio (the whole reference area always fits);
`Shrink` the larger. Mouse clicks are mapped back through the same factor (`button_at`). Scaled
text starts on a whole pixel. Camera shots (decision 0286) still see no screen UI; world
canvases (decision 0202) are unaffected. Without the resource nothing changes, so existing
reference images and hashes stay.

Helpers `ScreenUiScale::factor`, `layout_scaled` and `UiClip::rect_scaled` are public so other
drawers (an editor overlay, a test) lay out the same way.

## Rejected

- The window size as a resource the game reads: every game would rewrite its layout maths, and
  the window would write into the simulated world, so state hashes would depend on the window.
- A per-node scale: every module would have to know the window and keep its nodes in step.
- Snapping the factor to whole or half steps for the bitmap font: games that need crisp text can
  pick a reference that gives whole factors; uneven windows still get the right proportions.
