# 0710: Game shaders draw both eyes in one pass

Date: 2026-12-03. Status: accepted. Focuses 3 (performance), 4 (graphics), 1 (modularity).

## Context

Single-pass stereo (decision 0285) records every draw once for both eyes, but only for a
frame without game shaders (and without sprites, screen UI, world panels, bloom, a render
scale, foveation or ray tracing). A game that draws its look with its own shaders therefore
got a pass per eye everywhere, so it could neither use one pass nor measure what one pass
would save. Skinned meshes with a game shader quietly drew with the standard skinned shader
in the stereo pass.

## Options

1. Build the multiview form of every game shader with its normal pipelines. Doubles the
   compile time of every game shader on every machine, for a pass a desktop game never uses.
2. Make it the first time a stereo frame needs it, from the composed source kept for that.
3. Leave game shaders out of the one-pass path (as before).

## Decision

Option 2. A compiled game shader keeps, on a device with multiview only, its pipeline
layouts and the multiview form of its composed source (`multiview::source`, the same
conversion the engine's own shaders use: the view uniform becomes an array of two picked by
`@builtin(view_index)`). Its stereo lit pipelines (rigid and skinned) are made once, on the
first stereo frame that draws it (`GameShaderGpu::stereo`, `skinned_stereo`, a `OnceLock`
each). `stereo::draw` takes the one pass when every game shader of the frame has its stereo
form; one that fails to compile sends the frame back to a pass per eye, as before. Skinned
meshes with a game shader now draw with it in the stereo pass.

The game's own WGSL needs no change: it reads `view` as before, and the conversion keeps the
name.

## Consequences

- The other frame features 0285 leaves out still send a frame to a pass per eye.
- The headset path (OpenXR) does not use the one-pass path yet: that is XR-2, which changes
  the reviewed OpenXR files and needs the owner's review and a worn session.
- Tests `game_shaders_draw_in_one_pass` and `skinned_game_shaders_draw_in_one_pass`
  (`crates/marionette-render/tests/stereo.rs`): identical pixels to a pass per eye, half the
  main-pass draws.
- Cost, measured only on a software GPU (lavapipe, cloud, 4 cores), game-shader scene, two
  eyes at 1280x720, MSAA 4, `bench --eyes 2`, average frame: one pass 75 to 81 ms, a pass per
  eye 66 to 69 ms. The software GPU runs multiview as two serial passes and the frame is
  bound by it, so the saved recording does not show; what one pass saves on a hardware GPU is
  the owner's check (OWN-1). `MARIONETTE_SINGLE_PASS_STEREO=0` turns it off.
- The lit pipeline descriptor of game shaders is one function now (`LitSpec::pipeline`).
