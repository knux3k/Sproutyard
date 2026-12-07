# 0465: Crowd bakes: clips sampled into a pose image

Date: 2026-12-07. Status: accepted. Package ANI-8.

## Context

Every animated character is sampled, blended and skinned on its own: 500 knights cost
9.2 ms a tick (ANI-2). Crowds, armies and stands of spectators need thousands of copies that
only have to look alive. Engines draw those from baked animation: Unity's GPU instancing with
baked animation textures (vertex or bone textures), Unreal's vertex animation textures and
its Animation Sharing plugin. The engine needs the same, with its own rules: a file an agent
can make with one operation, deterministic bytes, and nothing that enters the simulation.

## Decision

- Operation `anim_bake_crowd` samples a skinned model's clips (all, or a list whose order is
  the clip numbers copies use) at a fixed rate (30 per second by default, 1 to 120) into a
  pose image: per frame, one row of three `vec4`s (a 3x4 matrix) per slot. The slots are the
  joints of every skin, each the joint's matrix in the model's space times its inverse bind
  matrix (what skinning reads), then every node that carries a rigid mesh (a helmet or sword
  on a bone), each the node's own matrix. A clip gets a frame at 0, 1/fps, ... and one on its
  last key, so blending two frames never reads past it.
- It samples with `sample::blend` on one layer, the code an `Animator` playing that clip
  uses, so a baked copy and a full character at the same clip time differ only by the step
  between frames (measured on the knight: 1.8 cm at the sword tip in a run, at 30 per second).
- The file (`<model>.crowd` beside the model by default) is little-endian binary: the line
  `sproutyard.crowd_bake/1`, counts, rate, the two mesh shares, the skin starts, the rigid
  nodes, the clip table, the model's path from the bake's folder, then the rows. It is a
  cache made from the model: a reader refuses any other version and says to bake again, so
  it has an `exempt` row in the frozen format manifest instead of a fixture. Every count is
  checked against the bytes before anything is allocated, and an image holds at most 2^20
  rows (48 MiB), so a broken file is an error, never a panic or a huge allocation.
- The knight's bake (`examples/assets/knight.crowd`, 8 clips, 41 joints and 9 rigid nodes,
  248 frames, 596 KB) is committed for the proofs; a test fails when it is stale.
- The two reduced meshes are not in the file: the bake keeps their triangle shares (0.3 and
  0.12 by default) and the renderer builds them from the model with the simplifier it already
  uses for levels of detail (decision 0080), as index lists over the model's own vertices. A
  bake therefore stays small and does not depend on the renderer's simplifier version.
- `CrowdBake` (format) lives in `engine-assets`, so both the animation crate (writing) and the
  renderer (reading) use one reader; the bake step lives in `engine-anim` (`crowd.rs`).

## Consequences

- Four focuses: modularity (one optional operation and a file, no change to `Animator`),
  context (an agent bakes with one call and gets clip numbers back, bounded to 32 clips),
  performance (no animation work per copy on the CPU; the image is uploaded once), graphics
  (rigid parts follow the pose, so a knight keeps its helmet and sword).
- Morph targets are not baked: crowd copies draw their meshes without them.
- A clip changed in the model needs a new bake; nothing notices a stale bake except a skin or
  joint count that no longer matches (refused with "bake it again").
