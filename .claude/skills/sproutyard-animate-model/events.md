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
