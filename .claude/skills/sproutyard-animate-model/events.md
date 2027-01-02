# Clip events and root motion

## Events at moments of a clip (footsteps, hit frames)

Put a file beside the model with the model's name and `.animevents.json`: for
`assets/hero.glb` it is `assets/hero.animevents.json`.

```json
{ "format": "sproutyard.animevents", "version": 1,
  "clips": { "walk": [ { "name": "footstep_l", "time": 0.0 }, { "name": "footstep_r", "time": 0.5 } ] } }
```

- Times are seconds into the clip (`anim_clips` lists each clip's `seconds` and, once the
  file is there, its marks). A wrong clip or time is refused with code `anim.events`.
- Each mark fires once per pass of the clip, at any speed, backwards too, and when a tick
  steps over it. Every playing layer with weight fires, so during a cross-fade both clips
  may: compare `event.weight`.
- The script gets them on the next tick: export
  `onAnimEvent(self, event)`; `event` has `name`, `clip`, `time`, `weight` and `entity` (the
  animated one). A model without a script hands them to its parent's script.
- Check without a script: `observe_events` with kind "anim_event" lists each one with its
  tick, so a scenario can pin them.

## Walks that move the entity (root motion)

For clips whose hips (or root bone) travel forward, add `RootMotion` with `bone` (from
`anim_clips`, usually the hips) and `mode`:

- "Transform": the entity's placement moves by the bone's travel (turned and scaled with the
  entity). For props and characters without physics.
- "MoveIntent": the travel per second goes into `MoveIntent.velocity` of the entity, or of
  its parent when the model sits under a character capsule; the controller moves it with
  collisions.

Only the horizontal travel moves the entity; the bone's height stays in the pose and the
mesh stays on the entity. In-place clips (most store packs) give no travel: leave
`RootMotion` off and move the character by speed instead.

Check: `observe_entity` after N loops: the entity moved N times the clip's distance;
`anim_pose` of the bone stays over the entity. A wrong bone is refused (`anim.root_bone`).

## Crowd copies that step their own legs (0838)

A clip fits one leg length; bodies of many shapes (`crowd.md` step 6) slide in it. A bake that
lists legs lets the GPU step each copy's for its own body, pace and stance.

1. Bake with `channels` and `gait`: `{"hips": "hips", "spine": "spine", "stance": 1, "stances":
   [0, 1], "legs": [{"bones": ["upperleg.l", "lowerleg.l", "foot.l"], "pair": 1, "side": -1},
   ...]}`. `pair` 0 is the front pair (arms count); `bend` is where a knee points if not as at
   rest; `stance` 0 carries on all legs, 1 on the back pair; `stances` are for far cards. Pass
   an idle clip too, for the rest of the body. In a `length` channel list thigh and shin only.
2. Put `CrowdGait {"arms": 1}` beside the `CrowdDraw`: the `Crowd` rows it draws walk, trot, run
   and stand by the ground they cover, on the legs and stance of their body (`body_set`).
   `arms`: an upright body's arms follow the idle clip (1) or swing with the stride (0).
3. From Rust, by row: `engine_nav::crowd::set_row_walk` (a clip, arms, and the way the ground
   faces; not saved). Your own hook's copies: keep an `engine_core::gait::GaitClock` each, call
   `advance` every tick, put what `walk` returns in `CrowdCopy.walk`.

To draw a tool in a copy's hand, ask `engine_anim::crowd::copy_bone` where it is (`bone` finds it
by name); with `arms` 1 it keeps the clip's place beside the body, at the height the body stands.

Never hashed or saved. Feet slide for a third of a second when a copy changes gait. Copies past `mid` play baked cycles: keep `mid` past where feet show.
