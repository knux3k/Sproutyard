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
A new component rather than a field of `FluidSurface`: every field of a component is required
in scene text, so a new one would break saved scenes. Drawing only; the step, saves and hashes
do not see it.

## Cost

None without it. With it, the frame pays decision 0870's split: the opaque models' depth
drawn again, one more pass, and in a headset a pass per eye.

## Checks

`an_edge_fade_draws_with_the_fading_shader_and_stores_it_only_when_used` (engine-fluid
`tests/draw.rs`). Pictures of a pond at 4 m and 8 m cells, before and after with a 0.5 m fade,
were taken with the CLI's screenshot on Vulkan; the round shader was compiled and drawn once
through the renderer's test harness.
