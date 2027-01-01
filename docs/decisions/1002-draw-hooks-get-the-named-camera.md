# 1002: Draw hooks get the camera the frame is drawn from

Status: accepted

## Context

`bench --camera`, the screenshot and frame tools, `window` and `xr` draw from the camera they are
given, but the frame was extracted without knowing it. Draw hooks (bulk, crowd, quad, sprite,
light, particle), sprite parallax, particle shading and the cloud layer took the first camera by
id. A game's level of detail was then chosen for the wrong place, so its measured triangle count
was wrong.

## Decision

- `extract_for(world, camera)` (and `FramePace::extract_for`) records the named camera.
  `FrameData::eye_camera` is what all view-only work reads. Every tool that renders from a named
  camera extracts for it. `extract` is unchanged for callers without one.
- Without a name, the eye is now the camera the window draws from (`FrameData::window_camera`,
  the rule `pick_camera` already had): the first without a `CameraTarget`, else the first. A
  mirror or monitor camera with the lowest id no longer decides the level of detail.
- The frame is still extracted once. With several camera views, hooks see the window camera.

## Not covered

- The far-view read-ahead runs in the tick, which has no viewer, and stays at the first camera.
  For another camera the draw hook's own requests are read one tick later.
- `bench --headset` turns the cameras after extraction, as before: hooks see the unturned
  forward direction.
- The editor's and `view`'s free cameras are not scene cameras.

## Reference images

`scroll-layers-far`, `round-world-water-far` and `round-world-water-edge` are drawn from a camera
other than the first and had been
saved with the first camera's eye: the first showed almost no parallax, the others surface detail
chosen for the wrong place. All three are saved again.
