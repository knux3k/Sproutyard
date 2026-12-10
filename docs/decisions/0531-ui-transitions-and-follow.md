# 0531: Screen UI transitions and nodes that follow a world entity

Date: 2026-12-10. Status: accepted. Roadmap package UI-7.
Focuses: modularity; performance (draw-time work only for nodes that ask); graphics.

## Context

A menu or HUD that appears and disappears should ease, and a health bar should sit over its
character. Doing it with scripts means a script per node, tween entries that fight a click
test, and a bar that lags the character by a tick.

## Decision

1. **`UiTransition`** (core, `engine_core::ui_motion`) on a screen node or widget panel.
   `shown` is where it goes; the system `ui_motion::run` (after scripts, before the `Off`
   update that follows them) notices a change, stores the progress it turned from (`from`),
   the tick (`since`) and the direction (`heading`). Progress is a pure function of those and
   the tick: `from + (to - from) * ease(easing, (tick - since) / ticks)`. It uses the tween
   easing names and `ease`, but not `Tweens` entries: a flip mid-way re-aims without a
   second entry, nothing accumulates, and a restored world continues exactly.
2. It counts the tick counter, not game time, so a pause menu fades in while the game is
   paused. (`Tweens` counts game time, so that route would freeze.)
3. Fade multiplies alpha, slide offsets the node by `slide * (1 - p)` layout pixels, scale
   resizes it about its centre (`UiMotion::node`, exact for every anchor). All of it is
   applied where the drawing is made (`extract` for plain nodes, `ScreenDrawHooks::collect`
   for widget panels, which also gives the window's click test the moved node), never to the
   `UiNode` itself, so authored data is not touched.
4. While fully hidden the entity gets `Inactive` (and loses it the tick `shown` turns true),
   so a hidden menu draws nothing, takes no click and no focus, unless
   `inactive_when_hidden` is false.
5. **`UiFollow { target, offset, world_offset }`** puts a node's centre on the screen point of
   a world entity. `extract` finds the target's place the way the world draws it (the
   interpolated, view-shifted matrix, so far-origin worlds work) and gives the renderer a
   world point; the renderer projects it with the view it draws into and places the node
   there. It is a drawing detail: not in the state hash, clicks use the node's own anchor
   (a mark, not a button), `ui_layout` does not report it. Behind the camera, off or
   missing targets draw nothing.

## Alternatives rejected

- Tween entries on the node: no way to turn round without leaving the old entry, and
  game-time clocks stop in a pause menu.
- Following in the simulation: the window size is unknown there, and the camera moves after
  the tick's interpolation.

## Focuses

Modularity: two optional components, no new widget. Performance: a scene without them runs
one empty query per tick and one in `extract`; followed nodes cost one projection. Graphics:
fades and slides without a shader. Token use: one page in `sproutyard-world-ui`.
