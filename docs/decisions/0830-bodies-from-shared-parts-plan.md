# 0830: Bodies built from shared parts planned as ANI-13 to ANI-18, FRM-9 and NAV-10

Status: accepted.

## Problem

A game wants every person and animal it draws built from one library of small parts on one
skeleton: per body the part in each place, about two dozen shape numbers and a seed, worked
out by the game. Bodies of hundreds of parts must look like one whole, thousands of different
bodies of several kinds must cost about what thousands of copies of one model cost today, and
a line of bodies may go from four legs to two, grow wings and fly. Checked against the code
at a7de1f7:

- A game can give rigid and skinned models a WGSL `vertex` function (game shaders, 0181 and
  0185). Crowd copies have none: `crowd.wgsl` is fixed.
- `CrowdCopy` has one uniform `scale`. The pose image holds model-space matrices (0466), so a
  bone cannot be lengthened per copy without walking the hierarchy.
- One bake is one model; nothing draws a body from parts.
- IK plants feet a clip already moves. Nothing decides where or when a foot steps.
- Crowd pipelines are made on the first frame with a crowd, card pipelines when an atlas is
  first drawn: a crowd that first appears in play has a late frame. Between runs only the
  driver's cache keeps compiled pipelines (0422).
- Cards cost about 16 MB per bake (ANI-10).
- Crowd rows never leave the ground.

## Decision

- **No game hook for the vertex stage; an engine feature driven by per-body values.** The
  same shape must reach the GPU copy, the CPU character, IK, picking, shadows and cards. A
  game's WGSL runs only on the GPU, so its result could not be matched by IK or a ray on the
  CPU, and every pass (shadow, atlas, depth) would need the hook too. A hook for crowd copies
  stays listed as later, reading the body record as laid out; it needs no `unsafe`.
- **Shape by bone groups through a compute pass**, not in the vertex stage and not by morph
  targets first: a local pose image beside today's, and per body copy a palette written each
  frame. Lengths, girths and sizes per named bone group; morphs only if measured worth it.
- **Parts welded to a shared body surface at bake**, drawn by one indirect multi-draw per
  pass and band from a GPU-built list of part instances. Shared edges get the same position,
  normal and skin weights and go through the same palette and code, so they meet exactly at
  any shape.
- **Stepping as a tick system on full characters; baked bands for crowd copies.**
- **Full characters draw through the body path** with a CPU palette, so the swap cannot
  change the body.
- **Cards per class of body**, not per body.
- **Rows in the air** as an opt-in crowd state, in the hash like any row position.
- Eight packages on `docs/ai/roadmap/bodies.md`: ANI-13 shape per copy, ANI-14 bodies of many
  parts, ANI-15 stepping, ANI-16 crowd movement, ANI-17 full bodies with parts to touch,
  FRM-9 no hitch at first sight, ANI-18 far bodies, NAV-10 rows that leave the ground.
  Numbers 0831 to 0849 are set aside for them; 0845 went to WLD-26 (plants whose copies differ, added later); 0846 went to legs that differ
  (ANI-17, added later); 0847 to 0849 stay spare.
- ANI-12 (per-copy looks) lands before the renderer packages here, and leaves one 32-bit lane
  in the instance for the body index. NAV-10 runs after NAV-8 and NAV-9 in their lane.

## Focuses

Modularity: all opt-in, a body index of 0 is today's copy, the game keeps every meaning.
Context: one page; each package names its files. Performance: a body is one copy and a few
draws, not a copy per part; each package states its cost against the 11.1 ms headset frame.
Graphics: seamless bodies of any shape, the same near and far.
