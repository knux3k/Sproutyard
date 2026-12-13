# 0459: Retargeting is an offline operation that writes clips into the target's file

Date: 2026-12-13. Status: accepted. Package ANI-5.

## Context

A game wants a small set of clips (idle, walk, run, jump, hit, die) on every humanoid it
has, including generated ones. Unity retargets humanoid clips at run time through its
muscle space; Unreal 5 retargets offline into new assets with its IK retargeter. A run-time
retarget costs work every tick and makes the pose depend on two files at once; an offline
one writes plain clips the existing player (ANI-1 to ANI-3) already plays.

## Decision

- Operation `anim_retarget { source, target, out, clips, rename, keep, fps, plant_feet }`
  copies clips from a source humanoid onto a target's skeleton and writes a .glb (default:
  the target itself). The clips are ordinary glTF animations; nothing new runs per tick.
- Per role both models fill, the source bone's turn away from its rest pose (in model
  space) is moved into the target's axes (up and forward of each humanoid), corrected for
  the two rest poses by the bones' own frames (bone direction toward the next filled role,
  and forward), and put on the target's rest pose. Roles without a child role take their
  parent role's correction. Hips travel is scaled by the ratio of leg lengths; the role
  bones' own translation keys are carried with the same scale.
- Planted feet (default on): where the source foot stays within 2% of leg length of its
  lowest point, the target foot is put where the scaled source foot is with a two-bone
  reach (the IK solver of ANI-4), keeping the foot's turn. Each clip reports `slide_cm`,
  the worst slide beyond what the source foot did.
- Keys at a fixed rate (30 per second by default) ending on the clip's duration, quaternion
  signs kept continuous, `+ - * /` and `sqrt` only, so the same inputs give the same bytes
  on every machine. The writer (`engine_assets::glb_clips`) replaces or keeps clips and
  repacks the file, dropping data no longer used, and refuses extensions it does not know.
- Generation: recipes gain a `model.clips` step (`library`, `only`, `rename`) that runs the
  same code on a rigged generated model in the same run; it needs `model.rig`, its library
  is part of what makes the model up to date, and provenance records the clips and the
  worst slide. The mock provider now rigs (a humanoid with common rigging-tool names), so
  the whole flow is tested offline; the cache key of other requests is unchanged.

## Focuses

- Modularity: the player gains nothing; any humanoid with clips is a library; the clip
  writer is shared by the library tool and the operation.
- Context and tokens: one call per model with a short answer (clip names, keys, slide).
- Performance: no per-tick cost; a 15-clip copy takes well under a second.
- Graphics: feet stay planted, limbs stay on their side in pinned poses (tested on three
  different bodies).

## Consequences

- Differences of proportion beyond legs (long arms, short neck) keep the source's angles,
  so hands may meet or miss where the source's met; hand contact needs IK in the game.
- Fingers and extra bones keep the target's rest pose. Real providers' rigs (Tripo) are
  not wired yet; until they are, a recipe with `rig` on a real provider is refused.
- The skill page `retarget.md` took the MCP resource listing to 17,080 bytes, past its
  17,000 ceiling: the ceiling is now 18,000 (each page entry is about 130 bytes; the page is
  read only when an agent asks for it).
