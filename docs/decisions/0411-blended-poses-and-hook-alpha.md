# 0411: Blended skinned poses, and what `alpha` means to draw hooks

Date: 2026-12-03. Status: accepted. Focuses 1 (modularity), 3 (performance), 4 (graphics).
Roadmap package FRM-1 (with decision 0410).

## Context

Under `FrameInterpolation` (0410) entity placements are drawn between the tick before and
the latest tick. Skinned models and particles must follow, or a character's body would slide
smoothly while its limbs step once per tick. The package asks for poses and particles
"sampled at the blended time". Poses (`Pose`, model-space node matrices) are written each
tick by the animation module from its clips; the renderer does not depend on that module.

## Options

1. Sample the clips again in the renderer at the blended time. Needs the animation module's
   rigs, clips and blend state on the render side, a new dependency and a second evaluator
   that must agree with the first.
2. Keep the tick before's `Pose` in the motion history and blend node by node: each matrix
   taken apart into scale, rotation and translation, blended like a placement (straight,
   short-arc rotation), put back together; morph weights straight.

## Decision

Option 2. The capture clones `Pose` only for models that have one, once per frame. A pose
whose node or weight count changed between the two ticks is drawn as it is now. Particles
need no history: they are functions of time, and a blended frame's shader and particle time
is `(tick - 1 + alpha) * dt`, with the emitter's placement blended.

Bulk, quad and sprite draw hooks keep receiving `alpha` (they already did). Its meaning is
now fixed: under `FrameInterpolation` entities are drawn `alpha` of the way from the tick
before to the latest tick, and a hook that keeps its copies' previous places blends them the
same way. Without the resource the loops draw the latest tick and pass 1, as before.

## Consequences

- Blending model-space matrices moves a child joint along a chord, not an arc, between two
  ticks: at most a fraction of a tick's rotation, invisible at 60 ticks a second.
- No engine draw hook keeps previous places yet; module copies (factory items, crowds) still
  step per tick until their module stores them.
- Proof: `cameras_look_at_blended_targets_and_poses_blend` in
  `crates/marionette-render/tests/frame_interpolation.rs`.
