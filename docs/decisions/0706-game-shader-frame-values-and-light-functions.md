# 0706: Frame values and light functions for game shaders

Date: 2026-12-02. Status: accepted.

## Context

A game that writes its own lighting model in a game shader (decision 0181) computes the lit
colour in `surface` and sets `unlit`. Two things were missing for that:

- Values that change once per frame and that every shader needs (the time of day, a planet's
  centre, a lamp the camera carries). A material carries only 16 numbers, and setting the same
  values on every material each frame rebuilds a bind group per material per change.
- A stable way to read the scene's lights. A shader that reads `lights.direction`,
  `lights.local_pos` and the other fields of `LightsU` breaks when the renderer changes how it
  stores lights, and REN-1 plans to replace the 16-light arrays with clustered lists.

## Decision

- Resource `GameShaderFrame { values: [[f32; 4]; 16] }` in `marionette_core::shader`. The
  renderer copies it into `FrameData::game_frame` and writes it to one uniform buffer, bound at
  group 3, binding 9 of every game shader material (rigid and skinned), and readable in both
  stages as `game_frame.values[i]`. The buffer is written only when the values change. Missing
  resource: every value is zero. Render data, not in scenes or the state hash.
- Named functions in `pbr.wgsl`, for the fragment stage: `main_light_direction()`,
  `main_light_color()`, `main_light_shadow(p, n)`, `sky_light(n)` and
  `local_light_diffuse(p, n, n_geo)`. They return what the standard material uses: the first
  directional light, its shadow map, the ambient or environment irradiance, and every point
  and spot light as plain Lambert with its falloff, cone and shadow. The standard material's
  local light loop now shares `local_attenuation` with them, so the two cannot drift.
- `docs/ai/SHADERS.md` says a shader with its own lighting reads lights only through these
  functions. A change to light storage (REN-1) keeps their names and meaning.

## Rejected

| Option | Why not |
| --- | --- |
| Frame values in the view uniform (group 0) | Every pipeline and the stereo views share that layout; the values only matter to game shaders. |
| A storage buffer of any length | Uniforms are read by every backend in the vertex stage; 16 vectors are enough for per-frame values, and per-object data belongs in materials or instances. |
| Expose `LightsU` as the contract | It is the renderer's internal layout and is about to change. |

## Cost

256 bytes of uniform buffer, written at most once per frame; one extra binding per game shader
material. The standard material's pixels are unchanged (reference images and pixel tests pass
on the software renderer). The light functions cost nothing unless a shader calls them.
Ray-traced shadows (decision 0093) are not in `main_light_shadow`.
