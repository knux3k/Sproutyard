# 0398: Baked light comes from a probe grid baked by the renderer

Date: 2026-12-14. Status: accepted. Focuses 4 (graphics), 3 (performance), 2 (tokens),
1 (modularity). Roadmap package REN-11.

## Context

Indoors, the engine's ambient light is one colour (`AmbientLight`, `SkyLight`) or the
environment's irradiance (`Environment`): the same in a dark corner as by a sunlit window,
and it never takes the colour of what the light bounced off. A ball rolling across a room lit
through a door should pick up the red of the sunlit floor. Ray-traced lighting (decision
0093) needs ray queries and has no bounce. Games with still rooms and moving actors fix this
with baked light: probes for what moves, light maps for what stands still.

## Options

1. Light maps: per-texel light on still meshes. Needs a second, non-overlapping UV set for
   every mesh, which the engine does not make (an open question under REN-11), and does
   nothing for moving objects.
2. A grid of irradiance probes, baked by a CPU path tracer. Same bytes on every machine, but
   a second copy of every model, material, texture and light rule, which drifts from what the
   renderer draws.
3. A grid of irradiance probes, baked by the renderer itself: each probe is a reflection
   probe capture (decision 0092) of the still scene, six small faces, projected onto
   spherical harmonics. Everything the renderer draws is in the bake as it is drawn.

## Decision

Option 3.

- Data: `LightProbes { extent, spacing, file, bounces }` puts a grid in a box centred on its
  entity, `floor(2 * extent / spacing) + 1` probes per axis (at most 64 per axis, 8192 in
  all). `NotBaked` keeps a moving object out of the bake. One grid per scene: the lowest
  entity id wins. Both are presentation: no system reads them.
- Bake: the operation `light_bake` (off the tick) draws the still scene from each probe into
  six 32-texel faces in linear light, reads them back and projects them onto first-order
  spherical harmonics (four numbers per colour), already convolved with the cosine lobe.
  The still scene leaves out `NotBaked` models, particles, crowds, bulk copies, sprites,
  screen UI, rain and reflection probes. Each bounce after the first draws the walls lit
  by the grid of the bounce before; `bounces` is 1 to 4.
- Drawing: the grid is one 3D half-float texture (three blocks along x, one per colour;
  the shader clamps inside a block so trilinear filtering never mixes colours). Inside the
  grid, and fading out over one spacing outside it, the lit shader takes its diffuse
  ambient light from the grid instead of `AmbientLight`, `SkyLight` or the environment's
  irradiance, and dims the environment's reflection by how much darker the grid is than the
  sky. Direct lights, shadows, probes and ray tracing are unchanged. Three trilinear reads
  per pixel, only while a grid is drawn.
- First order, not second: the grid is for soft bounced light; nine numbers per colour would
  more than double the reads for a slightly sharper direction.
- A missing or out-of-date bake file is not an error: the scene is drawn as without the
  grid, `Renderer::light_grid_note` says why, and `light_bake` with `check` reports it.

## Consequences

- Focus 4: rooms get colour bleed and dark corners on everything that moves through them.
  Focus 3: nothing changes for a scene without `LightProbes` (same pixels, same uniform
  path); a bake of 147 probes and two bounces takes about 2.5 s on a software GPU. Focus 2:
  one component and one operation, answers under 2 KB. Focus 1: game shaders call
  `grid_light(p, n)` themselves; the snippets that use `sky_light` do not read the grid yet.
- Light leaks through walls between probes on either side of them, as with every probe grid:
  keep probes in the air and a grid per room. Rotation of the entity is not used.
- Light maps stay an open question (REN-11).
