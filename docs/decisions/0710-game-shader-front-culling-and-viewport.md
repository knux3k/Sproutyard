# 0710: Front-face culling and the target size for game shaders

Date: 2026-12-03. Status: accepted.

## Context

An inverted-hull outline (a slightly larger copy of a mesh behind it, so only a ring round
its silhouette shows) needs two things a game shader did not have:

- Only the hull's back faces drawn. A game shader could draw back faces only by being double
  sided and discarding the front ones itself, which shades every front pixel for nothing and
  lets overlapping hulls blend twice.
- The size of the image drawn, in pixels. A hull pushed out by a width in metres turns into a
  hair-thin line far off and shimmers; holding a minimum width in pixels needs the pixel size
  at the vertex. `view.view_proj` gives the projection but not the target's size.

## Decision

- Option line `// @cull front` (and `// @cull back`, the default): the shader's draws drop
  front faces (`ShaderOptions::cull_front`). With `// @double_sided` it is an error. Shadow
  passes are unchanged.
- `ViewU` (the view uniform, group 0) gains `viewport: vec4<f32>`: width, height, 1 / width,
  1 / height of the target in pixels, for the world and screen views of every target; zero for
  light views. Readable in both stages of every game shader as `view.viewport`. `pbr.wgsl` and
  `particles.wgsl` declare it (the stereo views pack whole `ViewU`s, so both full declarations
  must match the Rust `ViewUniform`).

## Rejected

| Option | Why not |
| --- | --- |
| The game writes its window size into `GameShaderFrame` | Wrong for offscreen images, screenshots and each headset eye; the renderer knows the target. |
| A pixel-width outline pass in the engine | One style's effect; the two primitives let any game build its own. |
| Stencil for outlines | More state per pipeline; front culling plus depth covers the common case. |

## Proof

GPU tests in `crates/marionette-render/tests/game_shader.rs`: `cull_front_draws_only_back_faces`
(a plane seen from the front disappears, the standard model beside it stays) and
`shaders_read_the_target_size_in_pixels` (a shader compares `view.viewport` with the image's
160 x 90). Unit test `options_come_from_comment_lines` covers the option and the error.
