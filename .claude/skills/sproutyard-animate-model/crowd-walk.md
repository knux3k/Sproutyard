# Crowd copies that step their own legs, and rows that lie or sit

A clip fits one leg length. Bodies of many shapes (`crowd.md` step 6) slide or float in it. A
bake that lists legs lets the GPU step each copy's legs for its own body, pace and stance.

1. Bake with `channels` and `gait` (decision 0838):
   `"gait": {"hips": "hips", "spine": "spine", "stance": 1, "weight": 0.4, "stances": [0, 1],
   "legs": [{"bones": ["upperleg.l", "lowerleg.l", "foot.l"], "pair": 1, "side": -1}, ...]}`.
   `pair` 0 is the front pair (arms count), `side` -1 and 1 the two sides, `bend` which way a
   knee points if not as at rest. `stance` 0 carries on all legs, 1 on the back pair; `stances`
   are those baked for far cards. Still pass a clip such as Idle: it moves the rest of the body.
   List the thigh and shin in a `length` channel, never the foot.
2. Put `CrowdGait {"arms": 1}` beside the `CrowdDraw`. Rows of a `Crowd` it draws now walk,
   trot, run and stand by the ground they cover, each with the legs and stance of its body
   (`body_set`, `stance`). `arms`: how much the front legs of an upright body follow the idle
   clip (1) or swing with the stride (0). Kinds drawn by entities without it play clips as ever.
3. One row from Rust: `engine_nav::crowd::set_row_walk(world, crowd, row, Some(CrowdRowWalk {
   clip, arms, ground }))`, for a row that carries something or stands on a slope (`ground` is
   the way the ground faces). Not saved.
4. Copies of your own hook: keep a `engine_core::gait::GaitClock` per copy, call `advance` each
   tick with the ground it covered and `between` for the drawn moment, and set `CrowdCopy.walk`
   to what `walk` returns. `engine_core::gait::CrowdGaits` has the leg lengths. A copy's `position` is the ground
   under the body; its `scale` counts in its stride.

Presentation only: nothing here is hashed or saved. Copies past `mid` play baked cycles, so
keep `mid` past where feet can be made out.
Trap: ground steeper than 60 degrees counts as 60, and steps of stairs are not felt.

## Rows that lie, sit or kneel (0953)

Bake the clip, a lying one with the body's middle on the origin (from the feet, far cards
blur), then `engine.crowdPose(crowd, row, {clip, yaw_degrees})` (`null` ends it) or
`crowd_look`'s `clip`. Stop the row first. A posed row does not step.
