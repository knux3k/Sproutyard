# 0401: Tint, entity textures and world tiling

Date: 2026-12-03. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity).
Roadmap package REN-12.

## Context

`Material` replaced a whole model's look with three numbers and no texture (gap G21): a
script that tinted a generated model lost its textures, a built-in shape could not be
textured at all, and a stretched blockout box smeared its texture along the long side.

## Options

1. Add texture fields to `Material`. Changes a promised component and every hash
   (COMPATIBILITY.md).
2. New optional components beside `Material`, each doing one thing: a colour factor, a set
   of textures, a world-size projection.
3. Ask games to write a game shader for each of these. Works today, but every game repeats
   the same shader and loses the standard material's cut-outs, mipmaps and normal maps.

## Decision

Option 2.

- `Tint { color }` multiplies the instance base colour (CPU side, `instance_material`), so the
  model's textures, normal maps and cut-outs stay. White is exact (multiplying by 1), alpha
  below 1 draws blended. Works on skinned models too.
- `MaterialTextures { base_color, normal, metallic_roughness, emissive, occlusion, tiling,
  offset }`: PNG paths or `builtin:`/`game:` images, an empty string keeps the model's own.
  `Material` and `Tint` still set the factors. A given emissive texture on a material with no
  emissive factor glows at full strength.
- `WorldTiling { metres }` (checked above 0): texture coordinates from the world position,
  projected along the world axis the surface faces most (floors use x and z, walls x or z
  with y downward), one repeat per `metres`, then `tiling` and `offset`.
- Rendering: an entity with either component gets its own material bind group, made once
  per (model upload, part material, `Material` override, look) by
  `renderer/surfaces.rs` and kept in bounded maps (256 textures, 1024 groups; past that they
  are emptied and refilled). The material uniform grew two vectors (tiling and offset;
  metres and flags) and the material layout one texture (occlusion, binding 6, white by
  default). The fragment shader branches on the material uniform's flags, the same way for
  every pixel of a draw; models' own materials keep the flags at 0 and take exactly the old
  path. Occlusion scales sky, ambient and environment light only.

## Consequences

- No existing reference image changes: every reference rendered on this branch and on main
  (software GPU) is byte-identical.
- Draw groups gain one key part (the surface index); scenes without these components group
  exactly as before.
- Limits: skinned and morphed parts keep their own textures (tint works); ray-traced
  reflections show the model's own textures; cut-out shadows use mesh coordinates; a surface
  at 45 degrees between two axes shows a seam in world tiling. Bulk draws cannot use these
  components (they are entity components); a game shader reads per-copy values instead
  (decision 0402).
