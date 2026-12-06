# 0388: Post effects, one resource each, in one fixed order

Date: 2026-12-06. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity),
2 (context). Roadmap package REN-5.

## Context

The finished picture had two controls, `ToneMapping { exposure }` and `Bloom`. A game that
wanted a mood (warm sunset, cold night, a film look), a lens (vignette, colour fringes), a
crisper upscaled image, or eyes that adapt between a cave and daylight had to write its own
renderer pass, which the engine did not allow.

## Options

1. One `PostEffects` resource with every setting. One schema to read, but changing one
   effect means writing all of them, and an agent reads fields it does not need.
2. One optional resource per effect (`ColorGrading`, `Vignette`, `FilmGrain`,
   `ChromaticAberration`, `Sharpen`, `AutoExposure`, `PostShader`), combined by the engine
   in one documented order, in as few passes as possible.
3. A pass graph that games order themselves. Flexible, but every game and agent must learn
   the order rules and the cost of each pass; the fixed order covers what games ask for.

## Decision

Option 2, in `marionette_core::post`.

- Order (fixed): `PostShader` on the scene light; bloom's glow from that; then one pass:
  chromatic aberration where the scene is read, exposure (`ToneMapping` times
  `AutoExposure` times `ColorGrading.exposure`), white balance, contrast (log space around
  middle grey) and saturation, the tone curve, the lookup image (encoded to sRGB, looked
  up, decoded), sharpening (four neighbours, on displayed colours), vignette, grain (on
  the encoded value).
- Path: any effect sends the world to the floating-point target exactly as bloom does
  (decision 0064); the effects pass (`shaders/post_effects.wgsl`) replaces the bloom
  composite as its own pipeline, so frames with bloom and no effects keep the old
  pipeline and pixels. Without bloom the pass reads a black glow.
- Neutral: the extract drops a resource whose values change nothing (`is_neutral`, an
  intensity of 0), so a neutral resource is the same frame as no resource, at no cost.
  Within the pass every step is behind a flag that is the same for the whole draw.
- Auto exposure stays on the GPU: a 32 by 32 grid of mean log luminance (16 bilinear taps
  per cell), then one pixel that averages it and moves last frame's exposure (two 1 by 1
  images, used in turn) toward the target at `speed_up` / `speed_down` stops per second of
  game time. A new image, or time running backwards, starts adapted. Stereo eyes of one
  size share one adaptation (the first view of each size measures).
- Grain changes 24 times a second of game time, so a paused game and a test see one
  pattern.
- Lookup image: a strip of N squares of N by N (N 2 to 64), uploaded as a 3D texture with
  raw values; the error for another shape is a `render.asset` diagnostic.
- Presentation only: no system reads the resources. Probe captures skip them.

## Consequences

- No existing reference image or hash changes: every reference rendered on this branch and
  on main (software GPU) is byte-identical; the drift hash is unchanged.
- Frames with effects lose single-pass stereo, as bloom frames do.
- Sprites and UI are drawn after the pass and never graded (as with bloom).
- Focuses: graphics (the looks games ask for), performance (one pass, nothing when off, no
  read-back), modularity (each effect alone; own passes through decision 0389), context (an
  agent sets one small resource; one skill page lists them).
- Left for later: per-camera effects, depth of field and motion blur (other packages),
  effect blending between volumes.
