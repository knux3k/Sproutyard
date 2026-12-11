# 0729: `UiRay` turns any entity into a pointer for world panels

Status: accepted

## Problem

World panels (`UiPanel`, `UiCanvas`) take input from `UiPointers`, a resource "any source
writes each tick". Nothing wrote it in a headset run: an XR scene could show a menu that no
controller could press, and every game would have to write the same few lines of glue.

## Decision

- Component `UiRay { pointer, press, scroll }` in the world UI module. Each tick, in
  `Stage::Input` right before the panels read their pointers, every `UiRay` entity that is
  not `Off` puts one ray into `UiPointers`: origin at its `Transform` (or `Position`),
  direction its local -Z (as an OpenXR aim pose and a camera look), pressed while the input
  action `press` is above the pressed threshold, scrolled by action `scroll`.
- It replaces only the pointer with its own id, and takes out an id it wrote last tick once
  its entity is gone. Pointers set by tests, scripts or `ui3d_point` are left alone.
- A scene without `UiRay` returns before any query (no allocation per tick).
- For controller lasers: put `UiRay` on an `XrTracked` entity with source `LeftAim` or
  `RightAim` and bind its `press` action to `xr:<hand>/trigger`. A `Line` on the same
  entity draws the laser.

## Consequences

The ray follows the tracked entity as the previous tick left it (tracking runs in
`Stage::Logic`), one tick behind the headset: about 11 to 17 ms, below what a press on a
button can feel. Test: `engine-ui3d` `a_ray_entity_points_along_its_minus_z_and_presses_with_its_action`.
