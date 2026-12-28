# 0953: A crowd row can hold a pose

Status: accepted.

## Problem

A row was drawn in its kind's walk clip or its idle clip, and an idle row always faced the same
way. People who sleep, sit or kneel could not be drawn as crowd rows.

## Decision

- A row can hold a pose: one clip of its draw entity's bake and a facing (`CrowdRowPose { clip,
  yaw_degrees }`). It is drawn that way, at the clip's own speed, whether it stands or walks,
  until the game takes the pose away or the row is removed.
- Set by `engine_nav::crowd::set_row_pose(world, crowd, row, Some(pose) | None)`,
  `CrowdAccess::pose`, `engine.crowdPose(crowd, row, { clip, yaw_degrees } | null)` and the
  fields `clip` (-1: none) and `yaw_degrees` of the operation `crowd_look`, which leave the look
  alone when given alone, as `body` does. Read with `row_pose`.
- Drawing only: never in `Crowd::state` or the hash, and routes, steering and the nearby lookup
  do not see it. It is kept beside the row looks, 8 bytes a row that has one, and saved in the
  crowd module's bytes as a last block, written only when a crowd has a pose, so other crowds
  save the bytes they did and old saves load.
- Nothing new in the renderer: a lying clip is a clip, so skinned copies, shaped bodies, part
  libraries, shadows and image cards take it as any other. No instance bytes and no draws added.

Rejected: tilting the copy (`CrowdCopy::up`). It lays the standing pose down as a plank, sinks it
halfway into the ground, since a copy turns about its feet, and cards seen from the feet end are
wrong, since the atlas holds no views from below.

## What a lying clip costs far cards

Every card of a bake is as wide as the widest clip, and a bake's cards share one budget
(`CARD_ATLAS_BYTES`). Measured on the knight without its weapons, cell width by height:

| Clips baked | no lying clip | lying, middle on the position | lying, feet on the position |
|---|---|---|---|
| idle, walk (and lying) | 40x64, 12.5 MB | 68x64, 31 MB | 108x60, 46 MB |
| all 8 (and lying) | 44x48, 41 MB | 48x44, 46 MB | 64x36, 48 MB |

So a lying clip belongs with the middle of the body on the model's origin: a small bake then keeps
its sharpness and a full one loses a tenth of it, against a quarter from the feet. Standing copies
in the same bakes stay as close to their far meshes as before (10.4 % to 10.7 % of pixels from a
hill in every case).

## Limits

- The bake has to hold the clip; a number it lacks draws the bake's first pose.
- Other rows still step round a sleeper as round anyone standing, a circle at its position.
- A posed row that still has somewhere to go slides there: stop it with its goal or pace first.

Proof: `cargo test -p engine-nav --test crowd_poses`; `cargo test -p engine-agent --lib
crowd_look`; `cargo test -p engine-agent --test body_parts` (parts lying against whole models);
`cargo test -p engine-cli --test animation -- lying` (near, mid, cards; reference
`examples/reference/knight-crowd-lying.png`).
