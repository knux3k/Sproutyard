# 0464: Timeline cameras take their place from shot entities; cutscenes are reviewed as contact sheets

Date: 2026-12-12. Status: accepted. Package ANI-7.

## Context

A cutscene cuts and blends between camera positions and moves the camera along rails. The
renderer draws the first camera that draws into the window (decision 0413), so switching
cameras means switching entities on and off, which the renderer's frame blending and every
camera-specific setting (views, targets, layers) would see as different cameras. An agent
also needs to review a cutscene without watching it in a window.

## Decision

- A camera track drives one camera entity (its `target`). Its keys name shot entities:
  any entity with a `Transform` (or `Position`), aimed by its own `LookAt` when it has one.
  At time `t` the camera takes the place and rotation of the current key's shot; during the
  key's `blend` seconds it moves from the shot before with the key's easing (positions
  straight, rotations by normalized lerp on the shorter arc). A cut is a blend of 0. The
  camera itself must not have `LookAt`, which would override the rotation (a check warning).
- The lens: a shot with a perspective `Camera` (kept `Inactive`, so it never draws) gives
  its vertical angle; a shot without one keeps the lens of the nearest shot before it that
  has one; with none before, the lens is not written. So the lens, too, is a function of the
  time alone: a skip that never passes a narrow shot ends with the same lens as playing
  through (a first version that left the lens as last written failed this).
- A camera rail is a `path` track on a shot entity; camera tracks run after the other
  tracks of the tick so the camera sees the shot where it now is.
- `timeline_shots` loads the scene, plays the timeline from 0 (setting `playing` and
  `time`), runs ticks until the timeline reaches each listed time (at least one tick for
  time 0), draws the first camera track's camera offscreen with one kept renderer, and puts
  the frames into one PNG grid with the caption shown in each. Output: the sheet's path and
  SHA-256, ticks, times and captions per frame. `timeline_check` lists tracks and problems,
  bounded to 32 tracks and 20 problems.

## Consequences

- No renderer change: one camera entity draws, so views, targets and layers set on it hold
  for the whole cutscene.
- The window's frame blending (decision 0410) blends a cut over one frame unless its snap
  distance catches it; not checked on a window (unchecked line of ANI-7).
- A contact sheet's bytes are the same for the same input on the same renderer; across GPUs
  it is compared to a reference image within the usual tolerance.
