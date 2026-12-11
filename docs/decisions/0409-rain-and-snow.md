# 0409: Rain and snow round each view, stopped by a roof map from above

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity),
2 (tokens). Roadmap package REN-14.

## Context

Rain and snow could already be made with particles (decision 0403: a wrapping box that
follows a viewer). That needs an emitter per game and per view, does not know roofs, does not
follow the weather field and reads its rate from nowhere. A game wants one switch for weather
all round the player, slanted by the wind, kept off what is under a roof, and wet surfaces.

## Options

1. A ready particle prefab. No roofs, one box for every view, and the rate is the author's.
2. Drops simulated on the GPU with collisions. State per drop, a compute pass, and ordering
   that differs between machines; far past the budget.
3. Stateless drops drawn round each view: a hashed start in a box that wraps round the eye
   and a fall offset that depends only on time, culled by a small depth image of what stands
   above the eye, drawn from above with the shadow pass's pipelines.

## Decision

Option 3.

- Resource `Precipitation { kind: Rain | Snow, rate }` (engine core, presentation only),
  rate in mm/h of water, 0 to 500. With a weather field, the kind (snow when the cell's
  warmth is at or below 0) and rate at the first camera's cell are used instead; off the map
  the resource's numbers.
- Pass `renderer/precipitation.rs`, shader `precipitation.wgsl` (appended to `pbr.wgsl` for
  lights, fog and tone mapping). One instanced draw of six vertices per drop, no vertex
  buffer, after the particles. Drops fill a 24 x 16 x 24 m box from 6 m below each view's
  eye; the count is 20,000 (rain) or 30,000 (snow) times the square root of the rate over the
  rate that fills the box (25 and 4 mm/h). Four speed classes; their fall offsets are worked
  out on the CPU in double precision and kept inside the box, so drops do not jitter however
  long a game runs. Rain is a streak along its velocity (8.5 m/s down plus `Wind`), snow a
  soft flake (1.1 m/s, 0.8 of the wind, a slow wander). Each is at least 1 to 1.5 pixels
  wide and fainter when the drop is smaller, so a small picture still shows weather.
- Roofs: a 256 x 256 depth image over 32 m round the first view, drawn from 80 m above with
  the shadow pass's depth pipelines (so a roof is whatever casts a shadow), snapped to whole
  texels. A drop whose depth from above is past the image's (5 cm of slack) is under cover
  and not drawn. The culling keeps casters within reach of the image like a lamp's.
- Wetness: the lights uniform carries how wet surfaces look (rain: rate over 4 mm/h, at most
  1; snow 0), read by any shader with `weather_wetness()`. The standard material does not
  read it yet: a wet look of its own would change every rainy scene's picture at once, and
  it would have to know which surfaces are under a roof.
- Single-pass stereo steps aside while it falls (each eye draws its own box); probe captures
  get no drops.

## Consequences

- With `Precipitation` the frame pays one depth pass of the casters near the eye (256 x 256)
  and the drops; without it nothing.
- Views far from the first one (split screen, camera images) read no roof outside the image:
  rain falls through roofs there.
- Rain does not splash, puddle or run; that is the game's or a decal's (REN-7).
