# 0458: A humanoid description: bone roles found by name, checked by shape, corrected by a file

Date: 2026-12-13. Status: accepted. Package ANI-5.

## Context

Copying clips from one character to another needs to know which bone of each is the left
upper arm, the right foot and so on. Unity's humanoid avatar maps bones by name with a
configure screen to fix it; Unreal's IK rigs and retarget chains are set by hand. Models in
the pool, from generators and from rigging tools name bones in many ways (`upperarm.l`,
`mixamorig:LeftArm`, `Bip01 L UpperArm`, `arm_left`), and an agent cannot drag bones in a
screen. ANI-6's ragdoll already finds a few roles by name, without a file to correct it.

## Decision

- 21 roles in `engine_anim::humanoid`: hips, spine, chest, neck, head and, per side,
  shoulder, upper arm, lower arm, hand, upper leg, lower leg, foot, toes (`_l`, `_r`). Hips,
  head, upper and lower arms and legs, hands and feet are needed; the rest may be empty.
- Found among the skin's joints by name: prefixes (`mixamorig`, `Bip01`, `DEF`, `Armature`)
  and side marks (`.L`, `_r`, `Left`, `Right`, `l`/`r` tokens) are taken off, then each role
  has a short list of name patterns tried in order (`wrist` before `hand` for the hand).
- Checked by shape: each role is below its parent role in the hierarchy, arms and legs
  agree on which side is left, the feet are below the hips. Up is hips to head, left comes
  from the sides, forward is left x up. Leg length (hips height above the ankles) and arm
  length are kept for scaling.
- A sidecar `<model>.humanoid.json` (`sproutyard.humanoid` v1, `bones: {role: name}`, `""`
  for none) overrides any role; operation `anim_humanoid` shows what was found and can
  write the file; `project_validate` checks it. Codes `anim.humanoid` (shape) and
  `anim.humanoid_file` (the file).

## Focuses

- Modularity: plain data in the animation crate; the ragdoll, retargeting and later
  packages can share it.
- Context and tokens: one answer of 21 names plus a few numbers; a fix is one line in a
  small file instead of a screen.
- Performance: found once per model when an operation runs, nothing per tick.
- Graphics: wrong roles show as crossed limbs; the shape check refuses the worst before a
  clip is written.

## Consequences

- Names outside the patterns (other languages, numbered bones) need the file.
- A model whose legs or arms lie on the wrong side of its hips (a mirrored export) is
  refused with the reason instead of copied mirrored.
