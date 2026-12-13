# Lasers, ropes, aim guides and trails: lines

Three optional components (decision 0415, feature `line`, on in the default build). They are
drawn as flat ribbons that turn to face the camera, alpha blended and depth tested, with no
texture. Sizes are meters.

- `Line { points, width, color, end_color, closed }`: points in the entity's own space (its
  `Transform` or `Position`, not its parents'). The colour runs from `color` at the first
  point to `end_color` at the last by distance, so `end_color` with alpha 0 fades it out.
  `closed` joins the last point to the first. Up to 4,096 points. Corners are mitred, cut at
  twice the width.
- `LineBetween { a, b, width, color, end_color }`: a straight ribbon between the entities
  with scene ids `a` and `b`, following them each frame. Nothing is drawn while either is
  missing or inactive. A rope or tether: name the two bodies of a `Joint`.
- `Trail { seconds, width, color, end_color, points }` on a moving entity: each tick its
  place is appended to `points` (world space, oldest first) and points older than `seconds`
  (0 to 30) are dropped. Write `points: []` in a scene. The points are simulation state: saved,
  restored, hashed, so a screenshot at a tick is the same every time. `color` is at the
  entity, `end_color` at the oldest point. One width, no taper.
- A bad width (not 0 to 1000), too many points or `seconds` outside 0 to 30 refuses the
  scene with `line.line`.
- Check it with `observe_screenshot`; cost is one quad per segment, one batch for all of them.
  1,000 lines plus 1,000 trails build in about 1 ms of CPU (decision 0415).
- Not here: textured or dashed lines, round caps, a taper, debug shapes in a running game
  (`engine.debug.line`, package TLS-2, which shares `engine_core::ribbon`).
