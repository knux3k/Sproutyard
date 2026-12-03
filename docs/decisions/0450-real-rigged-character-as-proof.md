# 0450: A real rigged character as the animation proof

Date: 2026-12-03. Status: accepted.

## Context

Skinned characters, blend spaces and overlays had only been checked on `puppet.glb`, a
15-bone character the engine generates itself. A normal game character (41 bones with
IK helper bones, many meshes, an embedded texture, dozens of clips) had never been loaded.

## Decision

- The proof character is the KayKit Adventurers "Knight" (CC0, Kay Lousberg) from the
  CC0 pool, kept as `examples/assets/knight.glb` with 8 of its 76 clips (Idle, Walking_A,
  Running_A, Jump_Start, Jump_Idle, Jump_Land, 1H_Melee_Attack_Chop, Cheer): 0.7 MB.
  `tools/slim_glb.py` makes it from the pool file and drops every buffer region nothing
  uses; the animation data was the bulk of the original 3.7 MB.
- `examples/knight.scene.json` (made by `examples/knight.ops.json`) shows three copies: a
  blend space by speed (idle, walk, run) with a chest-masked overlay, a walk, a jump idle.
  It has stability mode `knight` and reference image `examples/reference/knight.png`.
- Tests in `crates/marionette-cli/tests/animation.rs` pin the clip list, five bones at
  three ticks, the recorded hash, the bind-pose vertex bounds and the image.
- The puppet stays the unit-test rig. Later animation packages that say "real character"
  use the knight.

## Consequences

- The model worked unchanged: no engine fix was needed for 41 bones, many skinned meshes,
  an embedded texture or IK helper bones.
- The source pack has no FBX, so the FBX route was not repeated here.
- Still checked on the software GPU only.
