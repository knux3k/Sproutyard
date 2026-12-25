# 0871: A fluid surface may fade where it meets the ground

Date: 2026-12-24. Status: accepted. On decisions 0439 (surfaces) and 0870 (scene depth).
Focus 4 (graphics), 3 (performance).

## Problem

A drawn fluid surface ends where its last wet cell's mesh cuts through the ground. With
coarse cells (4 to 8 m) on sloping ground the waterline is a hard, blocky edge, even with the
ground read finely (0869).

## Decision

A new component, `FluidSurfaceEdge { fade_m }`, beside `FluidSurface` on a field's entity: the
water's alpha falls to nothing over the last `fade_m` metres of gap between the surface and the
opaque scene behind it, along the view (`scene_gap`, decision 0870). It picks two more stored
shaders, `engine/fluid_surface_edge` and `engine/fluid_surface_round_edge`: the plain ones with
`// @scene_depth` and one line that scales the alpha, and the length as their third
parameter. They are stored only once a field fades, since every stored shader is built.
`depth_tint` (off by default) tints by the water each pixel looks through instead of each
cell's mean depth: the mesh's alpha is then the type's own (that of `FluidSurface::fade_m`),
and the shader applies Beer-Lambert over the same gap along the view, with no further reads.
Colour no longer steps from cell to cell, and water seen at a grazing angle is deeper.

A new component rather than a field of `FluidSurface`: every field of a component is required
in scene text, so a new one would break saved scenes. Drawing only; the step, saves and hashes
do not see it.

## Ripples

The pond still showed a regular checker in the middle. It was not depth: the same pond with
`waves` 0 shows none. The surface shaders laid three fixed waves whose crests met in a grid.
Both shaders (flat and round, with or without the fade) now use five waves whose directions
turn by the golden angle and whose lengths step by the golden ratio, over a slow drifting
warp, with deep-water speeds. Each wave fades out from 16 down to 8 pixels a wave length
(the pixel's footprint grows with distance and where the view grazes the surface), so far
water neither shimmers nor shows lines: from tick to tick the far third of a picture did not
change at all, and close up the waves stay irregular. The fluid surfaces example still
matches its reference images.

## Cost

None without it. With it, the frame pays decision 0870's split: the opaque models' depth
drawn again, one more pass, and in a headset a pass per eye.

## Checks

`an_edge_fade_draws_with_the_fading_shader_and_stores_it_only_when_used` (engine-fluid
`tests/draw.rs`). Pictures of a pond at 4 m and 8 m cells, before and after with a 0.5 m fade,
were taken with the CLI's screenshot on Vulkan; the round shader was compiled and drawn once
through the renderer's test harness.
