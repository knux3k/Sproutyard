# 0385: glTF occlusion, texture transforms, unlit, vertex colours and a second UV set

Date: 2026-12-06. Status: accepted. Focuses 4 (graphics), 3 (performance), 2 (context).
Roadmap package REN-3.

## Context

The glTF loader read base colour, metallic-roughness, normal and emissive textures, alpha
mode and sidedness. It skipped the occlusion texture, `COLOR_0` and `TEXCOORD_1`, and the
glTF crate refused any file that lists `KHR_texture_transform` or `KHR_materials_unlit`
under `extensionsRequired`. Nothing told an agent what a model lost on the way in.

## Options

For the second texture coordinate set, the one choice with a real cost:

1. Add a second UV pair to `MeshVertex` (36 to 44 bytes per vertex). Every mesh, game
   meshes and skinned ones included, pays 22 % more vertex memory and bandwidth for a
   feature few files use.
2. A second vertex buffer only for parts that need it. Every mesh pipeline (lit, shadow,
   prepass, game shaders, skinned) would need a second layout; decision 0180 turned this
   down for vertex colours for the same reason.
3. The mesh keeps one set. Per material, the loader reads the set its textures use (the
   base colour texture's, or the first texture's). A texture on another set is left out and
   noted. Free at run time.

## Decision

Option 3, with the rest as follows. A model that uses none of these features draws exactly
as before: no new bit is set, and every sample model and reference image is unchanged.

- Occlusion: `MaterialData::occlusion_texture` and `occlusion_strength`. The material
  uniform's `SURFACE_OCCLUSION` bit (decision 0401) turns it on; `surface.z` holds
  `1 - strength`, so an entity's own occlusion texture (strength 1) needs no change. Only
  ambient, sky and environment light are darkened, as in 0401.
- Texture transforms: `KHR_texture_transform` enabled. One `UvTransform` per material,
  taken from the same texture that picks the set, through the `SURFACE_UV` path with the
  rotation in `surface.w`. The order is scale, rotation, offset, with the rotation the
  extension's own example draws (its GLSL listing has the matrix transposed). Cut-out
  shadows use the same coordinates. The glTF crate exposes no transform on normal and
  occlusion textures; they follow the material's.
- Entity textures (`MaterialTextures`) replace a model's transform with their tiling, and
  keep the material's occlusion and unlit bits.
- Unlit: `KHR_materials_unlit` enabled; `SURFACE_UNLIT` starts the `Surface` with `unlit`
  set, so the result is base colour (times vertex colours) plus emissive, fog and tone
  mapping still applied. A game shader's `surface` function sees it and may change it.
- Vertex colours: `COLOR_0` fills `MeshData::colors`, which the existing
  `PARAM_VERTEX_COLORS` path (decision 0180) multiplies in. A model with `COLOR_0` now draws
  with it, as glTF says it should; no file the engine ships has one.
- Notes: `ModelData::notes` lists what was read but not drawn (an extension not in
  `GLTF_EXTENSIONS`, a texture on another set, a second transform), without repeats, at most
  `NOTES_LIMIT` lines. The importer copies them into its record's notes, so a model that uses
  only the features above has none.

## Consequences

- Focus 3: no new per-vertex data, one uniform branch per draw (as 0401), nothing for a
  material without the features. Focus 2: an agent reads one short line per lost feature
  instead of guessing from a picture.
- A file with occlusion on set 1 and colour on set 0 (a common bake) loses its occlusion,
  with a note. Option 1 or 2 can still be added behind a variant if such files matter.
- Proof: `crates/marionette-render/tests/model_materials.rs`, a lit pixel per feature on a
  square made in the test.
