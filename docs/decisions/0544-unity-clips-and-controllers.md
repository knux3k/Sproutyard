# 0544: Unity clips become glTF clips; controllers become animation graphs

Date: 2026-12-14. Status: accepted. Focuses 1 (modularity), 3 (performance), 2 (tokens).
Roadmap package AST-3.

## Context

Unity `.anim` clips and `.controller` state machines were skipped. The engine plays glTF clips
(decision 0025), can write clips into a GLB (decision 0459) and runs animation graphs
(decisions 0451 and 0452).

## Decision

Clips:
- A clip becomes `clip.glb`: the nodes its curve paths name (the animated object is `root`) and
  one animation of the clip's name. Plain Hermite keys are written exactly as glTF cubic
  splines (Unity's slopes are glTF's tangents, both scaled by the key gap); stepped or weighted
  keys and Euler curves (Unity's rotation orders) are sampled at the clip's sample rate into
  linear keys, at most 18,000 per channel.
- Values are in model space as the FBX converter writes models: Unity mirrors X on import, so
  positions become (-x, y, z) and rotations (x, -y, -z, w). A clip made for an imported model
  moves its nodes as in Unity. Merging into a model is `anim_retarget` / the clip writer.
- Humanoid muscle, material, script, active-flag and object-swap curves and events are counted
  per kind, not converted. Compressed legacy clips are refused with a reason.

Controllers:
- Parameters map by type (float and int to number, bool, trigger); layers keep weight,
  additive blending and a mask read from the `.mask` file (the top bone of each switched-on
  branch); states keep speed and the clip's loop flag; 1D and 2D blend trees become graph
  spaces with rate 0 (Unity blends at once) and sync on.
- Transition order: Any State first, then each state's list, so the graph's file-order rule
  (0452) picks the transition Unity picks. Soloed transitions win, muted ones are left out,
  exit transitions go to the start state, exit times past one loop are clamped to 1, and a
  duration in clip time becomes seconds through the source clip's length.
- Clip names come from the `.anim` file or the model's `.meta` (`internalIDToNameTable`, older
  `fileIDToRecycleName`).
- Proof: the Unity twin of the knight example graph drives the knight through the same six
  transitions at the same ticks.

Left out, counted: sub-state machines, synced layers, direct and nested blend trees, speed,
mirror and cycle parameters, transition offsets and interruption settings, IK passes.

## Focuses

Modularity: graphs and clips are ordinary engine files; nothing new runs per tick.
Performance: exact cubic keys keep clips small; sampled ones are bounded. Tokens: the import
record says in one line which clips a graph needs.
