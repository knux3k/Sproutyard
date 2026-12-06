# 0389: Game post shaders read the scene light and depth

Date: 2026-12-06. Status: accepted. Focuses 1 (modularity, custom code), 4 (graphics).
Roadmap package REN-5.

## Context

Game shaders (decision 0181) change a model's surface; nothing let a game run its own
full-screen pass (outlines from depth, scan lines, heat haze, a damage tint). REN-5 asks for
`PostShader`, a game's WGSL pass with scene colour and depth as inputs, following the game
shader rules.

## Options

1. Run the game pass last, on the displayed colours. Simple, but a pass that adds light
   (a glow, a heat shimmer over a lamp) clips before bloom and the tone curve.
2. Run it first, on the linear scene light, before bloom and the other effects: what it
   adds still glows and is graded like the rest of the scene.
3. A list of passes at chosen points. More than any request so far needs.

## Decision

Option 2. Resource `PostShader { shader, params }` (a stored name or a `.wgsl` file, up to
16 numbers). The source defines `fn post(i: PostIn) -> vec3<f32>`; the engine adds a prelude
with `PostIn` (uv, pixel, size, colour, depth, time), `scene_color`, `scene_color_uv`,
`scene_depth` and `post_params`, and reports compile errors as `render.shader` diagnostics
naming the line where the game source starts (as decision 0181 does).

- With a post shader that compiled, a view's world is drawn into the shader's own scene
  image and its own depth texture (made with texture binding, which the targets of the
  window and offscreen paths do not have), the shader writes the HDR image, and the rest of
  the frame (sprites included) uses that depth. Its images are made per target size on
  first use and freed with the size.
- A stored source is compared each frame (pointer first); a file is read once.
- A shader that does not compile leaves the frame as if it were absent.

## Consequences

- Multisampled targets give the shader sample 0 of the depth.
- No textures of its own and no `game_frame` values yet (left for a later package).
- The example `examples/shaders/ink-outline.wgsl` draws outlines where the distance jumps.
