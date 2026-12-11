# 0408: Clouds as one layer in the sky pass, shading the main light

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity),
2 (tokens). Roadmap package REN-14.

## Context

The sky (REN-8) has a sun, a moon and stars but no cloud, and the weather field (WLD-14)
says where cloud is without anything drawing it. A game wants a sky that is clear, broken or
overcast, ground that darkens under cloud, cloud that drifts with the wind, and cloud that
follows the weather field where there is one. A headset frame has about 1 ms of GPU time for
clouds and rain together.

## Options

1. Volumetric clouds (ray marching through 3D noise, many steps per pixel). The best look
   from every height, but tens of samples a pixel: several milliseconds per eye on mid-range
   cards, more on the software renderer, and it needs history (temporal reprojection) to
   look clean.
2. Cloud textures on a dome or a set of sprites. Cheap, but cannot follow a weather field by
   place, cannot shade the ground where the same cloud is, and needs art.
3. One analytic layer between two heights: where the eye's ray meets the layer's base, a
   density from cover (per place) and four octaves of value noise; light from one more read
   toward the sun; the same density function, read where the sun's ray to a surface meets
   the layer, shades the main light on the ground.

## Decision

Option 3.

- Resource `Clouds { cover, height, thickness, speed }` (engine core, presentation only:
  no system reads it, no hash changes). Checked: cover 0 to 1, height 1 to 20,000 m,
  thickness 1 to 10,000 m, speed 0 to 200 m/s.
- The layer is drawn by the `Sky` pass through a second fragment entry point,
  `fs_sky_clouds`, in the same shader module (`sky.wgsl`); its pipelines are made the first
  frame that has `Clouds`. Without `Clouds` the sky's pipelines are REN-8's and its pixels
  are unchanged. Clouds therefore need a `Sky`; without one nothing is drawn.
- The density function lives in `pbr.wgsl` (`cloud_density`, `cloud_shade`), reading the
  lights uniform: base height, thickness, a noise offset, and a square of 16 by 16 cover
  values of 2 km cells round the first camera (32 km), snapped to whole cells. One copy of
  the function, so the shade on the ground is the cloud seen in the sky. Flag
  `FLAG_CLOUDS`; without it `cloud_shade` returns 1 and lighting is bit for bit as before.
  `main_light_shadow` (game lighting, decision 0706) includes the cloud's shade.
- With a weather field (`WeatherAccess`, decision 0424) the cover square is a rectangle read
  of its cloud (`weather_read` at 2 km cells); cells whose centre is off the map keep
  `Clouds::cover`. The drift is then the weather's wind, doubled for air aloft; without a
  field it is `speed` along `Wind` (+X without one). The renderer never links the weather
  crate.
- The noise tiles every 192 km; the CPU keeps the offset (the view cell's place in the
  world plus the drift) below that in double precision, so detail does not fade far from
  the origin and does not jump when the view's cell changes (decision 0379). The drift is
  added up per frame from game time, so a change of wind speed never jumps the layer; the
  first frame starts at `velocity * time`, so one picture at a given tick is always the same.
- Lighting: the main light (the sun, or `TimeOfDay`'s moon at night) after crossing the
  layer toward it, a forward-scattering phase so thin cloud glows round the sun, and the sky
  light from above and below; far cloud fades into the sky over 20 km. The ground's shade
  keeps a fifth of the light at full cloud, for light scattered through it.
- Seen from above the layer nothing is drawn: that is REN-16.

## Consequences

- Cost per pixel is fixed (two density reads in the sky, one per lit pixel), so the cost
  follows the pixels, never the world or the weather. No half-resolution pass was needed at
  that cost; it stays open as a quality setting if a hardware run (OWN-1) asks for it.
- One layer: no towering cumulus, no cloud between layers, no light shafts.
- Games that light with their own function get the shade through `main_light_shadow`; a game
  shader that reads `lights` directly (against SHADERS.md) does not.
