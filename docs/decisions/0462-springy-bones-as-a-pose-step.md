# 0462: Springy bones as a pose step with their state in a component

Date: 2026-12-13. Status: accepted. Package ANI-6.

## Context

Hair, tails, ears, antennae and capes should lag, swing and sag as a character moves,
without a clip for every motion. Engines use spring or "dynamic bone" chains (VRM spring
bones, Unity's Animation Rigging damped transforms and the many dynamic bone assets,
Unreal's AnimDynamics and spring controllers). The engine's poses must stay deterministic
and saved with the scene, and a model without the feature must animate as before.

## Decision

- New optional components `SpringBones { chains }` and `SpringBonesState { tips, speeds }`
  (engine-written, hashed and saved). A chain lists bones root first, each the child of the
  one before; the last needs a child node, its tip. `stiffness` (per second squared),
  `damping` (share of speed lost per second) and `gravity` (world m/s²) per chain.
- The step runs last in the pose pass (after the ragdoll). Each bone's tip is a point in
  world space: `v += ((animated tip - tip) * stiffness + gravity) * dt`,
  `v *= 1 - damping * dt`, `tip += v * dt`; the tip is put back at the bone's length, the bone
  turns to point at it, and `v` becomes what the tip really moved. Root first, so each bone
  starts where its parent went. A tip four bone lengths away (a teleport) starts again from
  the animated pose. Plain `+ - * /` and `sqrt`.
- At load nothing swings: the kept state is applied, or the animated pose stands.
- Load refuses unknown bones, bones that are not parent and child, a last bone without a
  tip, or negative or non-finite numbers, with code `anim.spring_bones`.

## Focuses

- Modularity: one optional component, no new operation (agents use `component_set` and
  `anim_pose`).
- Context and tokens: one short section in the animation skill.
- Performance: a handful of vector operations per bone; nothing for models without it.
- Graphics: secondary motion without clips.

## Consequences

- No collision with the body yet (hair through a shoulder on a fast turn): a later package
  can add sphere colliders to chains.
- Springs act in world space, so a character moved by teleport resets them, and a character
  on a moving platform swings with the platform's starts and stops, as it should.
