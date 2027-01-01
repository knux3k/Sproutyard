# 0985: Fluid types may glow

Status: accepted. On decisions 0439 and 0871 (fluid surfaces). Focus 4 (graphics).

## Problem

Lava was drawn as orange water: a thin tongue of it faded into the ground and light sand washed
its colour out, so in a small picture a player could miss what burns the boats. A cell is drawn
as its top layer, so a film of water a millimetre deep hid lava under it altogether.

## Decision

A liquid in a `*.fluids.json` may have a `glow`, 0 (the default) to 16: the light it gives off, as
a multiple of its colour. Both surface shaders draw such a type as molten: opaque however thin, a
dark crust with a ragged rim, bright cracks between its plates. The pattern moves with the flow in
two copies that take turns every five seconds, so it never shears apart, and its finer cracks fade
before they are smaller than a pixel.

Vertex colours are bytes and had no free channel. In a field where a type glows, the lower half of
the alpha is a plain type's alpha and the upper half a glowing one's share of the strongest glow;
the shader gets that glow as its sixth parameter. A field without one builds the same meshes with
the same parameters as before.

A layer thinner than `min_depth_mm` no longer hides a glowing one under it.

It lights nothing around it: a game adds a `PointLight` or an emitter where it wants one
(`games/paper-boats` does). Refused: shaders of their own for glowing fields (four more to build
and keep the same), and a glow per dissolved type.

Drawing only: no step, save or state hash sees it.

## Checked

`a_glowing_type_marks_its_corners_and_tells_the_shader_its_light` (engine-fluid), pictures of
Paper Boats at phone size, and the reference images of the fluid surfaces example, unchanged.
