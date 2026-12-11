# 0467: Hand poses from the hand's state, and reacting layers driven by parameters

Date: 2026-12-10. Status: accepted. Package ANI-9.

## Context

A hand that grabs (INP-6) needs fingers that look like they hold what it holds, whether a
tracked controller, a pad or a mouse drives it. Characters also need small reactions that no
clip carries: leaning into a turn, flinching from a hit, glancing at something, breathing.
Engines do the first with hand pose assets blended by grip input plus collision checks
(SteamVR skeletal poses, Unity's XR Hands and Hand Poser assets, Unreal's grip pose
blending) and the second with additive layers (Unity's additive animation layers, Unreal's
additive and look-at nodes). The engine needs both with its own rules: deterministic poses,
flat data an agent writes in a scene file, no new field on any existing component, and no
dependency from the animation module on the hands module.

## Decision

- New optional components in `engine-anim`: `HandPose` (on a hand model), `HandGrip` (on a
  thing a hand holds: which grip pose to close to) and `HandPoseState` (engine-written)
  in `hand_pose.rs`; `AnimReact` and `AnimReactState` (engine-written) in `react.rs`. A model
  without them animates as before: the drift hash and every pinned hash are unchanged.
- Poses are clips of the model read at their start (`open`, `fist`, `point`, `pinch`, and
  a list of `grips`); an empty name is the rest pose. Only finger bones (`fingers`, each a
  knuckle-to-tip bone list) take them, so the arm keeps what clips and IK give it.
- The hand's state comes through a new core hook, `HandReader` (offered by the hands module
  in `init`, as physics offers `RayCaster`): grip, trigger, what it holds and the grabbable
  thing it points at. Every hand source fills the same reading, so a tracked hand, a pad and
  a mouse shape fingers alike. Without a hand, parameters `grip` and `trigger` of
  `AnimParams` drive it (a script or graph).
- Shape rule: holding gives the held thing's grip pose (its `HandGrip`, else `fist`) at
  full weight; pointing at a grabbable thing in reach pre-shapes 30 % toward its grip pose;
  otherwise `fist` = grip x trigger, `point` = grip x (1 - trigger), `pinch` = trigger x
  (1 - grip), `open` = the rest. Weights move over `fade` seconds and are kept in
  `HandPoseState`, so a save restores a half-closed hand.
- While holding, each finger closes from `open` toward its shape in 8 steps, one ray per
  joint and step through `RayCaster`, and stops `pad` metres before the held thing's
  collider (hits on anything else are ignored, so a palm collider or a table does not stop
  it). Fingers run last, after IK, so they close round the object where the arm put the hand.
  Without physics they close fully.
- `AnimReact` layers are additive turns on the blended pose, after overlays and before IK
  (so a reach still lands): `Lean` (acceleration parameters, degrees per m/s², capped),
  `Flinch` (a parameter above 0 starts one, is put back to 0, decays as `(1 - t/time)²`),
  `Look` (a weighted, cone-limited look reusing ANI-4's solver) and `Breathe` (a sine on
  the tick clock, `libm`). Each is driven by `AnimParams` named after its `param`, so a
  graph or a script sets them. A flinch in progress lives in `AnimReactState` (hashed,
  saved); everything else is stateless.
- Load refuses a missing clip or bone, a finger whose bones are not parent and child, or a
  layer without its parameter, time or axis, with stable codes `anim.hand_pose` and
  `anim.react` naming entity, component and field.
- Test asset: a self-made hand (`examples/assets/hand.glb`, CC0, written by
  `crates/engine-anim/examples/make_hand.rs`) with five three-bone fingers and still clips.

## Focuses

- Modularity: two optional components and a core hook; the animation crate still does not
  depend on hands or physics, and a game swaps the rules by writing `AnimParams` itself.
- Context and tokens: no new operation; agents use `component_set`, `component_get` and
  `anim_pose`. One skill page.
- Performance: nothing runs for a model without the components (no query per tick is added).
  A hand blends a handful of finger rotations; rays run only while holding.
- Graphics: fingers no longer pass through held things; reactions add life without clips.

## Consequences

- XR-3 (tracked hand joints, poking UI) builds on `HandPose`; the headset module's own
  `XrHand` can offer the same reading later through `HandReader`.
- A finger that already touches the object in the open pose stays open: grips should start
  from an open hand that clears the object.
- `Lean` reads acceleration from parameters, not from the body: a script computes it (a
  velocity difference per tick).
