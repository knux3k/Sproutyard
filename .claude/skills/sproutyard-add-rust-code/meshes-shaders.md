# Meshes, images and shaders from game code

Page of skill `sproutyard-add-rust-code`.

- Mesh: build a GameMesh (`engine_core::mesh`; `GameMesh::grid` for height fields),
  store it with `GameMeshes::set_in(world, "patch", mesh)`, draw `Model { asset:
  "mesh:patch" }`. Storing again rewrites it (same sizes reuse GPU buffers); culling, level of
  detail and shadows apply. A mesh stored anew every few ticks: set `fixed_detail: true`, or
  under `LevelOfDetail` the renderer simplifies it each time. Bending meshes (creatures posed by your own code): give the mesh
  `joints` and `weights`, draw it from a bulk draw hook with one joint palette per copy in
  `BulkDraw::palettes` (joint matrix times inverse bind); game shaders work on it too.
- Per-copy look in bulk: give `BulkDraw::shader` and `BulkDraw::values` (one `[f32; 4]` per
  copy); the shader reads it as `v.value` in `vertex` and `i.value` in `surface`.
- Image: `GameImages::set_in(world, "screen", GameImage { .. })`, show `game:screen` in a
  sprite, UI image, world quad or shader texture; `update` it each frame (same texture).
- Shader: WGSL with `fn surface(s: ptr<function, Surface>, i: SurfaceIn)` and/or
  `fn vertex(v: ptr<function, Vertex>)`, in a `.wgsl` file or stored with
  `GameShaders::set_in`; add `ShaderMaterial { shader, params, textures }` next to the
  `Model`. Engine lighting still applies. Errors are `render.shader` diagnostics. Full
  contract: the engine's SHADERS guide.
- Ready effects: `// @include <snippet>` pastes a library snippet (listed in the SHADERS
  guide, "Snippet library") or your own (`game:<name>` stored with `GameShaders::set_in`, or
  a `.wgsl` file); name it before writing the same maths again.
