# 0402: Per-copy values on bulk draws

Date: 2026-12-03. Status: accepted. Focuses 3 (performance), 4 (graphics), 1 (modularity).
Roadmap package REN-12.

## Context

A module that draws thousands of copies in bulk (`BulkDraw`) could give them one material or
one game shader, but nothing per copy: a colour, a glow, a state or an animation phase meant
one draw per copy, or a mesh per variant.

## Options

1. A fifth per-instance vector in `InstanceData` for every instance. Simple, but every
   instance of every draw grows from 112 to 128 bytes, in the hot upload path, for a feature
   few draws use.
2. A second instance buffer bound only for game-shaded bulk draws. No growth, but every
   pass, the culling scatter and the shadow copies would have to keep two buffers in step.
3. Reuse the instance's emissive slot. Bulk copies never had per-copy light (it was always
   zero); a flag bit in `params.w` says "this slot is the copy's value".

## Decision

Option 3.

- `BulkDraw::values: Vec<[f32; 4]>`: copy `i` reads `values[i]`, copies past the end read
  zero. Used only with `BulkDraw::shader`; the standard shader never sees it.
- The renderer writes the value into the emissive slot and sets `PARAM_COPY_VALUE` (4) in
  `params.w` (`copy_value` in `renderer/models.rs`), for rigid and skinned bulk copies.
- In WGSL, `Vertex.value` and `SurfaceIn.value` (`vec4<f32>`) carry it; the game-shader
  vertex entry points pass zero light for flagged copies, and the ray-traced hit shader
  ignores their emissive slot. `VsOut` gained one flat vector; the standard entry points
  leave it zero, so their pixels are unchanged.

## Consequences

- No instance grows; a game-shaded bulk draw without values is drawn exactly as before.
- A game shader's `vertex` function may change `value` before it reaches `surface`.
- `JobDraw` (bulk copies from TypeScript job arrays) has no shader and no values; a game
  that needs both registers its own bulk draw hook.
