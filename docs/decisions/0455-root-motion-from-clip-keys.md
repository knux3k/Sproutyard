# 0455: Root motion measured from clip keys, applied as placement or MoveIntent

Date: 2026-12-10. Status: accepted. Package ANI-3.

## Context

A walk made with travel in it (the hips move forward) must move the character, not slide
the mesh off it and snap back at every loop. Unity's Apply Root Motion and Unreal's root
motion from montages do this. The engine must keep it deterministic over long loops and
let physics characters keep control of collisions.

## Decision

- A new optional component `RootMotion { bone, mode }`. Each tick the bone's travel over
  the step is measured per clip from its keys: `T(to) - T(from)`, plus one clip's whole
  travel `T(end) - T(start)` per wrap (negative backwards), mixed by the weights the pose
  uses. Measuring from keys, not from the previous pose, is what keeps a looping walk going
  across the wrap and makes ten loops cover ten times the clip's distance.
- Only the horizontal part (model x and z, after the bone's parent transforms) moves the
  entity; height stays in the pose. In the pose the bone is held over its rest spot in x and
  z, so the mesh stays on the entity. Overlays do not move the entity; IK runs after, on
  the pinned pose.
- `mode: Transform` adds the travel (turned and scaled by the entity's Transform) to the
  `Transform`, to `Position` when present, and to the `ChildOf` placement of a child.
  `mode: MoveIntent` writes travel per second into `MoveIntent.velocity` of the entity, or
  of its parent when only the parent has one (a model under a character capsule), for the
  controller to carry out next tick with collisions.
- Nothing is stored between ticks: the step is computed from the layer times before and
  after the advance, so saves, restores and hashes are those of the existing components.
- A bone the model lacks is refused at load (`anim.root_bone`).

## Consequences

- Focuses: modularity (a component, no change for models without it), tokens (two
  fields), performance (one channel sampled four times per clip per tick), no graphics
  change.
- No turning from the root bone's rotation yet; a turn-in-place clip turns the mesh, not
  the entity. Added when a package needs it.
- In `Transform` mode a body that physics moves overwrites the travel: characters use
  `MoveIntent`.
