# 0598: Clouds and weather seen from above

Date: 2026-12-12. Status: accepted. Package REN-16 (on decisions 0408, 0409 and 0605).
Focuses 4 (graphics), 3 (performance), 1 (modularity), 2 (tokens).

## Context

REN-14 drew the cloud layer from below only: the sky pass gives each sky pixel the layer's
colour over a 16 x 16 square of 2 km cells round the first camera. A view from far above (a
map view, an eye at `ViewScale` 1,000, a world held in a hand) is over the layer and saw
clear land while the weather field held fronts and storms. A round world (decision 0605) had
no layer at all.

## Options

1. Clouds as meshes or impostor cards placed from the field. Popping, sorting, and a mesh
   per cloud; nothing to see from inside.
2. A ray-marched volume (many steps per pixel through a 3D noise). The look of film, but tens
   of samples per pixel, far past 1 ms per eye at headset size.
3. One analytic piece per pixel: the ray's stretch through the layer (two planes, or two
   spheres round a planet) and through the air under it, each shaded from one sample of the
   field's cover and the REN-14 noise, with octaves chosen by how wide a pixel is there.

## Decision

Option 3, in a pass of its own (`renderer/cloud_shell.rs`, `shaders/cloud_shell.wgsl`, one
line in the world pass after the sky dome).

- **Shell.** A full-screen triangle after the sky. Per pixel: the stretch through the layer
  and the stretch under it, composited front to back, blended over the scene and depth-tested
  against it at the place where the first piece hides a quarter of what is behind it (so
  ground just ahead of an eye inside cloud stays clear). On flat ground the shell takes the
  rays that look down from an eye at or above the base, and shafts; the sky pass keeps the
  layer seen from below, and from inside it now counts only the cloud still above the eye
  (bit-identical below the base). On a round world the shell draws everything and the sky
  pass leaves the layer out.
- **One look.** Entering from below, inside and above use the same density and the same
  remaining depth, so a climb is fog, then the top, with no jump (tested: crossing the base or
  the top by a metre changes the picture by under 2 of 255 on average).
- **Far grid.** Extract samples the weather field (through `WeatherAccess`, as REN-14) into a
  far grid in the lights uniform: on flat ground 48 x 48 cells from 2 km, doubled until the
  grid reaches twelve times the eye's height over the top; round a world the face strip, 19
  cells a face. A cell is a `u32`: cover in 16 bits, rain in signed steps of 0.02 mm/h
  (negative is snow). The near 2 km square blends into it over its outer cells. A smooth
  warp of up to a cell bends the grid's edges so fronts are not stair steps.
- **Detail by distance.** Octaves `k = log2(1500 m / pixel footprint)`, 0 to 4. Below one
  octave a cell is drawn as its share of cloud (part cloud, part clear) instead of thin cloud
  all over. The ground's shadow picks octaves the same way. The cost follows the pixels the
  layer covers, never the size of the field or the world.
- **Top.** The sun on the layer's top, self-shading toward the sun, and relief from the
  noise's slope, faded in with the second octave and only where the ray enters near the top.
- **Shafts.** Eight steps along the stretch under the layer, within three haze lengths,
  read the far grid's rain; snow hides three times as much. Skipped behind cloud that hides
  all. Nearer than 1,500 m the REN-14 drops are the rain.
- **Half resolution.** New resource `CloudQuality { half_resolution }` (presentation only,
  absent means off): the look goes into a half-size premultiplied image and a depth beside
  it (a view-input pass like ambient occlusion) and is laid over the view at full size.
  Single-pass stereo steps aside while it is on; probe captures draw at full size.
- **Off costs nothing.** Without `Clouds` (or without `Sky`) no far grid is made, no shader is
  built and no pass is recorded. No field was added to an existing type, nothing enters the
  state hash, and every reference image of REN-14 is unchanged to the pixel.

## Why

One sample per piece is the only way to stay near 1 ms per eye while seeing a whole front;
the field's own cells already say where cloud is, so far off they are drawn as they are and
noise is spent only where a pixel can show it.

## Consequences

- Cost on the software renderer (Lavapipe, 1920 x 1080, MSAA 1, p50): the coast front from
  50 km 47 ms without `Clouds`, 208 with (+161 ms, 78 ms per megapixel), 118 at half
  resolution (+70, 34 per megapixel); over the top of the layer 50, 186 and 110. A
  hardware run is listed for the owner (OWN-1).
- Round worlds: the weather field crosses face edges as it does (not tried with PHY-15), so a
  front can stop at an edge; the face side is taken as a quarter great circle (within 2%); noise
  does not drift with the wind there.
- What stands inside the stretch under a shaft or the layer gets that stretch's whole haze
  (the pass cannot read the depth it tests against), so hills in rain show thin bands at the
  horizon. See-through objects drawn after the shell are not hazed by it.
- The flat far grid's cell size doubles as the eye climbs, so far cloud can shift slightly at
  those heights.

## Rejected

- Option 2 (ray march): many samples per pixel. Option 1 (meshes): popping and no inside.
- A field added to `Clouds` for quality: existing components and resources keep their
  fields; a resource of its own is opt-in.

## Open question (REN-16)

The glow of air round a world seen from outside (a blue rim on the limb, a red band at the
terminator) needs from `Sky` what it does not hold: the atmosphere's thickness above the
ground (a scale height or a top), and a centre and radius to draw it round (today `Sky` is
a backdrop at infinity for an eye on flat ground). Either `Sky` reads `RoundWorld` and gains
a thickness, or a resource of its own holds both.

## Later: Windows start-up (2026-12-12)

On main's Windows stability job every render mode started slower after this landed (Linux
did not move), and five to ten modes went past the 20 s hang limit at tick 0. Timed on one
Windows runner (WARP, FXC as wgpu's DX12 compiler), the first frame took 1.7 to 2 times as
long; frames after it were unchanged. Half of that was the 9 KB of far cells added to the
lights uniform, which every shader declaring it pays for; half was the far-cloud code in the
lit shader, which FXC inlines and unrolls into every lit pipeline. Changed, with the same
pictures (the six `clouds-above-*` references bit for bit on lavapipe):

- The far cells are a read-only storage buffer of their own (group 1, binding 18,
  `Shared::cloud_far_buffer`), written only on frames with a far grid.
- `cloud_noise_lod` reads its octave count (always 4) from `cloud_far_size.y`, so compilers
  keep one loop body instead of four copies of the 3D and 2D noise.
- `cloud_shade` and `cloud_cover_any` pick their inputs per kind (flat, round) and read the
  density, the warp and the four cells at one call site each; the rain and snow streaks read
  `cloud_shade` once.

First frame on that runner, before this package / with it / now: game shaders 10.3 / 20.0 /
14.3 s, round world 7.1 / 13.9 / 10.3 s, 2D 2.3 / 4.4 / 3.1 s. The rest (about 40% over
before) would go only by building the far-cloud code into the pipelines of scenes that use
it. The stability harness now gives the first tick up to 120 s (decision 0745).

## Focuses

- Graphics (4): fronts, showers and a round world's weather are seen from above, inside and
  below as one layer.
- Performance (3): one sample per piece, detail only where pixels show it, a half-resolution
  setting, nothing when off.
- Modularity (1): a pass in its own file reading only `FrameData`; the renderer still does
  not link the weather crate.
- Tokens (2): one new resource with one field; the skill page says it in four lines.
