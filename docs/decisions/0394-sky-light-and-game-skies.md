# 0394: Environment light follows the sky; game skies

Date: 2026-12-06. Status: accepted. Roadmap package REN-8. Focuses 3 (performance), 4
(graphics), 1 (modularity).

## Context

`Sky` (decision 0393) draws a background that changes with the sun. Surfaces must change with
it: a noon sky lights the ground blue-white from above, a sunset sky warm from one side, the
night sky barely at all, and shiny surfaces reflect what is there. The environment of
decision 0066 is built on the CPU (an equirectangular image, six blurred mip levels and nine
irradiance coefficients, about 1 ms in a release build) and was built only when its source
changed. Rebuilding it every frame of a moving sun would spend that millisecond every frame;
never rebuilding it leaves noon light on a night scene. Games also want skies of their own
(painted, alien, cartoon) without a dome model.

## Options

1. Rebuild the environment every frame. Simple, 1 ms of CPU each frame, a hitch on slow
   machines.
2. Rebuild on the GPU (render the sky to a cube, filter with compute). Fast, but a new set of
   passes, formats and a path that differs per backend; the CPU path stays for images.
3. Rebuild on the CPU only when the sun has moved a set angle, cut into small steps run a few
   per frame while the old texture keeps lighting.

For game skies: a new hook in the lit shader, or a separate pipeline whose shader is
`pbr.wgsl` plus a sky prelude plus the game's function.

## Choice

Option 3, and a separate pipeline for skies.

- `Environment { image: "" }` with a `Sky` is built from the sky (the same atmosphere or
  gradient function as the background, in Rust, without the sun disc, which the directional
  light already gives, and without stars). The first build is whole, as for an image.
- After that, when the sun has moved more than 2 degrees from where it stood at the last
  build, or the look changed, a re-filter starts: 4 steps of 32 base rows, one step per
  blurred level (5), one for the irradiance: 10 steps, at most 3 per frame
  (`STEPS_PER_FRAME`), so a re-filter takes 4 frames and the old texture lights meanwhile.
  A re-filter that is running is finished before a newer one starts, so a fast sun never
  starves it. The steps the frame ran are `RenderStats::sky_steps` (`observe_stats`), and a
  test holds it to the cap through a day.
- A `Shader` sky lights through its `zenith`, `horizon` and `ground` colours (a gradient);
  the game shader itself is not sampled on the CPU.
- A game sky is `fn sky(i: SkyIn) -> vec3<f32>`, appended to `pbr.wgsl` and the engine's sky
  functions (`sky_atmosphere`, `sky_gradient`, `sky_stars`, `sky_discs`), so it can build on
  them. It gets fog and tone mapping through the same `finish` as models. Group 2 is the
  sky's uniform (112 bytes). Pipelines for the final and HDR targets are made when first
  needed; the one-pass stereo pipeline on the first stereo frame. A compile error is a
  `render.shader` diagnostic naming `Sky` with the line where the game source starts, and no
  sky is drawn until it compiles. Stored sources are compared each frame, files read once
  and again on asset reload.

## Focuses

Performance: no environment work while the sun stands still; while it moves, a bounded slice
of the 1 ms build per frame; nothing at all without `Sky`. Graphics: light, reflections and
background agree through the day. Modularity: a sky is one game function, no renderer fork.
