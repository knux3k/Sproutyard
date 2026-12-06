# 0512: The pointer reaches the simulation as recorded actions

Date: 2026-12-06. Status: accepted. Roadmap package INP-2. Focuses: modularity and token use;
performance checked.

## Context

Scripts could not read where the cursor is, so a game could not click on the world, aim at
the cursor or drag. The area rule says anything the simulation reads from a device arrives
as recorded input, so a replay and a lockstep peer see the same thing. Recordings hold
action changes, not device inputs (`marionette-input`).

## Decision

1. The window sets five directly set actions (`marionette_core::pointer`), each only when its
   value changed, at the next tick to run: `pointer.x` and `pointer.y` (0 to 1 across the
   game view, from the top-left corner, y down), `pointer.inside` (1 while the cursor is over
   the focused window and not locked), `window.aspect` (width over height) and
   `pointer.hover` (scene id of the top-most `UiButton` under the cursor, 0 for none). They are
   recorded like every action, so a recording replays to the same hash in a window of any
   size or headless.
2. Over a screen widget panel with no press held, the window also sets `ui.screen.node`,
   `ui.screen.x` and `ui.screen.y` (decision 0525) with `ui.screen.down` 0, so panels show
   hover and hover moves focus (decision 0526) through the code that already handles presses.
3. Rays and projections are computed in `marionette_core::pointer` from the recorded values
   and the camera's components only (`Camera`, `Transform`, `Position`, `LookAt`,
   `CameraView`, `CameraTarget`), with `+ - * /`, `sqrt` and `libm` (determinism rules).
   A camera with a `CameraView` takes the pointer inside its rectangle and that rectangle's
   aspect; a `CameraTarget` camera uses its image's aspect. Without a camera named, the
   top-most view under the pointer is used, else the first camera that draws into the window.
4. Scripts: `engine.pointer` (`x`, `y`, `inside`, `hover`), `engine.screen.aspect`,
   `engine.screenRay(x, y, camera?)` and `engine.worldToScreen(position, camera?)`.

## Rejected

- Device inputs `axis:PointerX`, `axis:PointerY` and `window:Aspect`, as the package first
  said: a device value reaches the recording only through an action a game binds to it, so a
  game without such a binding would lose the pointer in a replay while its script had read
  it. Directly set actions are always recorded and hashed.
- Hover computed in the simulation from the pointer: `UiButton` rectangles depend on the
  window's pixel size and the player's own UI scale, which never enter the hash. The window
  runs its existing hit test and records the answer, as it does for clicks.
- Window pixels as the pointer: a replay in another window size would hit other things.

## Consequences

A windowed run records pointer changes while the cursor moves over the window (at most five
actions a tick, none while it is still or locked). Scene ids above 2^24 cannot be named
exactly by `pointer.hover`, as with `ui.screen.node`. Touch contacts stay with PLT-3.
