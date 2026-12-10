# 0731: Cameras kit

Date: 2026-12-10. Status: accepted (KIT-6). Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

The kits area had no spare number left (0670 to 0679 are all on packages), so this record
takes the next number from 0705 on and has a row in DECISIONS.md.

## Decision

- The kit `cameras` is one script, `camera.ts`, on an entity with `Camera`, `Transform` and
  `LookAt` (`camera.prefab.json`), and an input map with `look_x`, `look_y` (right stick) and
  `mouse_x`, `mouse_y` (`axis:MouseX/Y`). It watches the first entity with the tag `target`
  (`player`), else the entity of that name, and writes the camera's `Transform.translation`
  and `LookAt` once a tick.
- Modes: `follow` (behind and above at `distance`, `pitch`, `yaw`), `side` (side-on, with the
  view kept inside `room` on x and y), `top` (from high above, `room` on x and z), `orbit`
  (turned by stick and mouse) and `first` (at `eye` above the target, turned the same way).
  Each mode has tuned defaults (`MODES`) under what a scene sets.
- The third-person modes chase a focus: the target led by its averaged speed
  (`look_ahead`, at most `look_ahead_max`, averaged over `lead_smooth`), held inside a dead
  zone, then eased with time constant `smooth`. `follow` and `orbit` cast a ball (`radius`)
  from the focus to the camera and stand in front of the first hit, never nearer than
  `min_distance`; they pull in at once and go back out over `return`.
- Shake is a message, `camera.shake {amount}`: an amount from 0 to 1 that falls by
  `shake_decay` a second and moves eye and look point by seeded `engine.noise2`, scaled by the
  amount squared. Cuts are a message, `camera.cut {mode, seconds}`: with seconds, the camera
  eases (`CubicInOut`) from where it was to the new mode's live place; with 0 it jumps and adds
  1 to `MotionSnap`, so the window does not slide it there. Orbit and first person start from
  the angles the camera had. Event `camera.cut {mode, ticks}`.
- All state is `self.state.cam` (focus, last target place, averaged speed, angles, wall
  distance, shake, a running cut).

## Why

- The camera is simulation, not presentation: a script's `engine.screenRay` and
  `engine.worldToScreen` read it, and orbit and first-person angles come from recorded input,
  so it must be in the state hash and in saves. Moving it once a tick and letting
  `FrameInterpolation` (decision 0410) draw it between ticks gives even motion on any screen:
  the kit's test draws 144 frames a second over 60 ticks and finds the cameras evenly spaced
  and the runner still in their view.
- The lead uses an averaged speed because a character controller sometimes makes a short step
  for one tick; with the raw speed the lead collapsed for that tick and the camera stopped.
- `LookAt` instead of a rotation: the renderer turns the camera after blending eye and target,
  so a moving look point stays smooth, and the script needs no quaternions.
- Messages for shake and cuts let any script (a hit, a landing, a cut scene) drive the camera
  without importing the kit.

## Rejected

- A Rust camera module: everything needed exists for scripts (`shapeCast`, `noise2`, `ease`,
  `MotionSnap`), and kits do not change the engine.
- Smoothing in the renderer (camera lag that only the window has): screen rays and tests would
  see another camera than the player.
- Turning the player's body in first person: that is KIT-9's character; it can read the
  camera's `self.state.cam.yaw`.

## Consequences

- A scene without `FrameInterpolation` still works but draws the latest tick, as every body.
- Cost: see `kit.json`.
