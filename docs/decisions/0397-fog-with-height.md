# 0397: Fog with height

Date: 2026-12-06. Status: accepted. Focuses 4 (graphics), 3 (performance), 2 (context).
Roadmap package REN-10.

## Context

`Fog { color, density }` fades surfaces with distance alone (exponential squared). Real fog
lies low: it fills valleys and hollows while hilltops and the sky above stay clear, and it
glows warm where the sun shines through it. A game could not get either without its own
renderer pass. Particles were never fogged, so smoke in a foggy valley stood out bright.

## Options

1. Fields on `Fog`. Changes the shape of a promised resource (COMPATIBILITY.md) and makes
   every fog scene state height values it does not want.
2. A new optional resource `FogHeight { base, falloff, sun_tint }` that modifies `Fog`,
   read only when `Fog` is there.
3. Ray-marched volumetric fog with light shafts. Far better looking in shadowed scenes, but
   a pass of its own at several milliseconds; it is a later package's work, not this one.

## Choice

Option 2.

- Density is full below `base` and falls by e every `1 / falloff` meters above it. The fog
  along a ray is the exact mean density over the heights the ray passes (closed form, one
  `exp` per end, a short series where `falloff * height` is tiny so f32 keeps its digits),
  times the plain fog's distance, through the same exponential squared as `Fog`. Below
  `base` a level ray sees exactly the plain fog, so a scene tuned for `Fog` keeps its look
  at the ground.
- Looking toward the first `DirectionalLight`, the fog color turns toward `sun_tint` by the
  cosine to the 8th power (a soft glow about 30 degrees wide). Set it to `Fog.color` for no
  warming. Under bloom it is mapped back through the tone curve like the fog color, so a
  fully fogged pixel comes out the same with and without bloom.
- The sky background uses the same function, at its old pretend distance along its ray, so
  the sky above clears and the horizon fogs with the valley.
- Particles are fogged per vertex (one particle is small), with the same formula, only when
  `FogHeight` is present: alpha particles turn toward the fog color, additive ones fade.
  Plain `Fog` still leaves them alone, so `Fog` alone gives the old pixels everywhere.
- Off costs nothing measurable: one uniform flag test in the lit shader (`FLAG_FOG_HEIGHT`,
  1024), no pipeline variant; the plain fog path is the old arithmetic.
- `falloff` must be above 0 (`check_fog_height`); 0 would be plain `Fog`.

## Consequences

- Sprites and world quads (`WorldQuads`, text in the world) are not fogged: they have no
  lighting uniform, and in practice they are UI and labels that should stay readable.
- Mono, stereo and `RenderScale` all draw through the same lit shader and particle shader.
- Volumetric light shafts remain a separate package.
