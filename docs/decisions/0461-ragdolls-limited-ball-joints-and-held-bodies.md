# 0461: Ragdolls from limited ball joints, held bodies and a blend on the finished pose

Date: 2026-12-13. Status: accepted. Package ANI-6.

## Context

A character that falls, is hit or dies needs its limbs handed from the animation to
physics, and back when it gets up. Engines do this with a body per main bone joined by
limited joints (Unity's ragdoll wizard with CharacterJoint, Unreal's physics assets with
constraint cones) and a blend between the simulated and the animated pose. The engine had
`JointKind::Ball` with no limit, so a limb could fold through the body, no way to switch a
body between following and falling, and the animation crate cannot depend on physics.

## Decision

- Physics: a new joint kind `JointKind::Cone { axis, swing, twist_min, twist_max }`: the limb
  (`axis` in this body's space) may lean at most `swing` radians from where it pointed when
  the joint was built, in any direction (Rapier's coupled y-z angular limit: a true cone,
  not a box of two angles), and turn about itself within the twist limits. 2D: a hinge in
  -`swing` to `swing`. Existing kinds are untouched.
- A new core component `KinematicHold {}` (in `engine_core::spatial`, registered by
  physics): a `Dynamic` body that has it is moved by its `Transform` like a kinematic body;
  taken off, the body is dynamic again from where its `Transform` is, keeping the speed the
  held moves gave it. Only bodies whose `RigidBody` says `Dynamic` are switched, and the
  check visits held and kinematic bodies only, so no other scene changes.
- Animation: new optional components `Ragdoll { physics, blend, blend_time, parts }` and
  `RagdollState` (engine-written: where the parts lay when physics last let go). Each part
  names a bone and the entity carrying its body, whose origin sits on the bone's origin,
  turned as the bone. The step runs last in the pose pass, after clips, overlays, IK and
  hand poses:
  - `physics` off: the bodies are held and follow the finished pose.
  - turned on: the holds come off and `blend` is 1 at once (the bodies start where the
    bones are, so nothing jumps); the main bones take the bodies' rotations, the root part
    also its place.
  - turned off: the bodies' poses are kept in `RagdollState`, the holds go back on and
    `blend` falls to 0 over `blend_time`, the pose moving from the kept one to the
    animation's (normalized linear interpolation, `+ - * /` and `sqrt`).
  The character's own `Transform` does not move: a game that wants it to stand up where it
  fell moves it.
- Operation `ragdoll_build`: finds a humanoid's hips, spine, chest, head, upper and lower
  arms and legs by name (side marks such as `.L`, `_r`, `Left` removed; roles can be named),
  makes one body per bone (capsules along the limb, a ball for the head, sizes as shares of
  the hips-to-head distance, total mass 70 kg by default), cone joints at the spine, neck,
  shoulders and hips, hinges at elbows and knees bending the human way (from a `forward`,
  +z by default), and the `Ragdoll`. Bodies that are not joined but touch in the rest pose
  are made thinner until they do not, so a ragdoll never starts inside itself. The plan is
  a pure function in `engine-anim` (`ragdoll_plan`); the operation turns it into entities.
- Load refuses a part naming a bone the model lacks, a bone twice, a bone not below an
  earlier part, or a blend out of range, with code `anim.ragdoll`.

## Focuses

- Modularity: physics and animation stay apart (a core component carries the hand-over);
  the joint kind and the hold are useful alone (a held door, a carried crate let go).
- Context and tokens: one operation with a bounded answer (12 rows); a game switches with
  one field (`component_set` or a script).
- Performance: nothing runs for a model without `Ragdoll`; the hold check visits held and
  kinematic bodies only. 20 ragdolls measured in `engine_budgets::animation_ragdoll_budgets`.
- Graphics: falls and hits without clips; limbs stay within human limits.

## Consequences

- Like hinges, a cone takes its zero from the bodies' poses when the joint is built: a
  scene saved as a file while ragdolled rebuilds its joints from that pose on load (saves
  through snapshots keep the joints).
- A character controller's own capsule touches the held bodies: give the bodies
  `CollisionLayers` (`ragdoll_build` `layers`) that leave it out.
- Getting up (a clip from lying, picked by which side is up) is a game's or a later
  package's work; the blend gives the hand-over.
