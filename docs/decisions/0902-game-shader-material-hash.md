# 0902: Game shader materials are found by a hash, not a text key

Date: 2026-12-25. Status: accepted. On decisions 0181, 0774. Focus 3 (performance).

## Problem

`sync_game_shaders` ran for every `ShaderMaterial` of a frame (the distinct ones of the
frame's meshes, then one per bulk draw). For each it built a text key with one `format!` per
parameter, looked the material group up by that text, then cloned the shader name and the key
into the frame's slot list, and `evict` looked every key up again in a third map. A frame of
540 materials over 40 distinct ones (5 parameters and one texture each) made 8,116
allocations and took 0.35 to 0.71 ms.

## Decision

- A material group is found by a `u64` hash of its shader name, parameter bits and texture
  names (`material_hash`, made without allocating). Every hit is checked in full
  (`Material::is`: same shader, same parameter bits, same textures), so two materials whose
  hashes collide are two entries of one list and a collision can never draw the wrong group.
- One `Material` holds what the group was made from, its group, its uniform buffer and views,
  and the frame it was last drawn at; the three maps keyed by text (groups, buffers and views,
  last use) are one map by hash.
- A frame's slot is the material's (hash, id). Ids are never reused, so a slot whose material
  was let go finds nothing, as a missing text key did.
- The slot list is refilled in place each frame.
- Eviction (`SPARE_MATERIALS`, `RECENT`), the dropping of a shader's or an image's materials,
  and the problems reported are as before.

## Measured

Release build, lavapipe, 540 `ShaderMaterial` slots over 40 distinct materials (8 shaders,
5 parameters, one texture), `sync_game_shaders` alone, median of 2,000 frames after 50 warm-up
frames, three runs each:

| | before | after |
|---|---|---|
| time per frame | 348, 441, 709 us | 37, 48, 48 us |
| allocations per frame | 8,116 | 0 |

The drift hash and every engine-render test, the drawing ones on a GPU, are unchanged.
