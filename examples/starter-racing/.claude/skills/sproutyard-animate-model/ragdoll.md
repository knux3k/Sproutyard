# Ragdolls and springy bones

## A character that falls and gets back up

`ragdoll_build { scene, id }` on a humanoid with a glTF `Model`: one body per main bone
(hips, spine, chest, head, upper and lower arms and legs), cone joints at spine, neck,
shoulders and hips, hinges at elbows and knees, and a `Ragdoll` on the character. Bones are
found by name; give the others by role in `bones` (`{ "upperarm_l": "L_UpArm" }`, roles in
the error). Also `mass` (kg, 70), `blend_time` (s, 0.5), `forward` (+z), `physics` (start
fallen), `layers` (`[member, collides_with]`: keep the bodies off the character's own
controller). The answer lists each body's role, bone, entity, shape and joint.

- `Ragdoll.physics` true: the bodies fall from where the bones are, keeping their speed,
  and the pose follows them (`blend` 1). Set it from a script or `component_set` on a hit.
- false: the pose blends from where they lay back to the animation over `blend_time`
  (`blend` falls to 0); the bodies follow the bones again and still push and get hit.
- The character's own `Transform` stays put: move it to where the hips lie (`anim_pose`)
  before blending back, and play a getting-up clip.
- Joints are `Joint` kinds Cone (`axis`, `swing`, `twist_min`, `twist_max`) and Hinge: edit a
  body's limits with `component_set`. Refused: code `anim.ragdoll`.
- Check: `observe_physics` shows `awake` 0 once it lies still; `anim_pose` on the hips.

## Hair, tails, antennae

`SpringBones { chains: [{ "bones": ["tail_1", "tail_2"], "stiffness": 80, "damping": 6,
"gravity": { "x": 0, "y": -9.81, "z": 0 } }] }`: bones root first, each the child of the one
before, the last with a child node (its tip). Higher `stiffness` holds the clip's pose;
`damping` 0 swings for ever; `gravity` makes it sag. Tips and speeds are kept in
`SpringBonesState` (saved). Refused: code `anim.spring_bones`.
