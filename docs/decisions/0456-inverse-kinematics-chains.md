# 0456: Inverse kinematics as chains on the blended pose

Date: 2026-12-07. Status: accepted. Package ANI-4.

## Context

Characters must put a hand on a handle, look at what matters and stand on uneven ground
without a clip made for each case. Engines solve this with IK after the clips are blended
(Unity's `OnAnimatorIK` and Animation Rigging constraints, Unreal's Two Bone IK, Look At,
FABRIK and Leg IK nodes). The engine needs the same reach with its own rules: deterministic
poses, flat data an agent can write in a scene file, and no state that a save must carry.

## Decision

- A new optional component `AnimIk { chains, hips }` (crate `engine-anim`, `ik.rs`). It
  runs inside the animation step right after overlays, on the local pose of the same tick,
  and writes the `Pose` the renderer skins with. A model without it animates as before (the
  drift hash and every existing animation hash are unchanged).
- Four chain kinds, one flat struct (`IkChain`) with the fields every kind may use: `Reach`
  (two bones: analytic, law of cosines), `Look` (one or more bones share a turn toward the
  target, limited to a cone of `max_angle` degrees around the clip's direction), `Chain`
  (FABRIK, at most 32 passes), and `Foot` (a `Reach` leg whose target comes from the ground).
- Chains run in list order, each on the pose the one before left. A `Look` that turns the
  chest goes before the `Reach` of an arm on it, so the hand still lands.
- The bend of a two-bone limb keeps the side the clip gives it unless `pole` names a world
  point; a straight rest limb with no pole bends to the side its middle bone sits on, else
  a fixed perpendicular. A target out of reach gives a straight limb pointing at it.
- Targets are world points, or an entity (`target`) plus `point` as an offset in world axes.
  Poles and points are in world space, because an agent places targets in the scene, not in
  a rig's axes. The look `axis` is the one value in a bone's own axes.
- `weight` blends each chain bone's local rotation from the clip toward the solved one
  (normalized linear interpolation), so a chain fades in or out by one number.
- The solve is stateless: no smoothing, nothing kept between ticks. Saves, restores and
  hashes are those of the components. Smoothing, where wanted, is a script fading `weight`.
- Math is `+ - * /` and `sqrt` (rotations by the shortest arc between two vectors, never
  `acos` or `slerp`), plus `libm::cosf` and `sinf` for the cone limit (area rules).
- Load refuses a chain with an unknown bone, the wrong bone count for its kind, bones that
  are not parent and child (except `Look`), a weight outside 0 to 1, or too many passes,
  with the stable code `anim.ik_chain` naming entity, chain and field.

## Consequences

- Hand poses (ANI-9), headset arms (XR-3) and touch UI arms build on `Reach` and `Look`.
- No per-joint angle limits on `Reach` and `Chain` yet: a target behind a knee bends it the
  wrong way unless a `pole` says otherwise. Added when a package needs it.
- Rotation twist is the shortest arc's: a long `Look` chain can roll the head slightly.
