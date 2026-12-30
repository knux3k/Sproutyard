# 0955: A shader's `vertex` function can say it moves nothing

Date: 2026-12-28. Status: accepted.

## Problem

The depth passes of a view (ambient occlusion, the depth that `scene_gap` and soft particles
read, the prepass of ray-traced frames) draw opaque models with the engine's own pipeline,
which knows nothing of a game shader's `vertex` function. So `MeshCalls::draw_static` leaves a
model out when its shader has one. That is right for waves and wind. But a function that only
works out colours or uvs per vertex, a cheap way to paint ground, loses the same: things on that
ground have no contact shade, and a game had to draw the ground twice to get it back.

## Decision

- The option line `// @still` says that `vertex` moves nothing. Such a shader gets no shadow
  pipeline of its own, so the model is in the depth passes and casts through the standard
  pipeline, like a shader without the function. Skinned models follow the same rule.
- The renderer holds the shader to it: the hook keeps the position, calls `vertex` and puts the
  position back. A shader that says it and moves vertices draws unmoved, everywhere the same.
  Without that, the lit pass and the depth passes would disagree, and shade and shadows would
  sit where nothing is drawn.
- The line without a `vertex` function is an error, like other options that would do nothing.
- Shaders that do not say it draw as before.

Rejected:

- Finding it out from the source. A position can be written through a pointer in a helper or a
  snippet, so a text search would guess, and a wrong guess shows as shade in the wrong place.
- Running the `vertex` function in the depth passes. It would give moving shaders their contact
  shade too, but needs three more pipelines a shader (single view, both eyes, ray-traced
  prepass) and runs the function once more per vertex. It can still be added beside this.

## Result

`a_still_vertex_function_keeps_contact_shade` paints the floor of the ambient occlusion scene.
With `// @still` the picture is the same to the bit as with the colour set in `surface`: 7,260 of
57,600 pixels are shaded. Without the line 995 are. One that also moves the floor gives the same
picture as one that does not.

## Limits

- `// @cut_shadows` shaders stay out of the depth passes, still or not: they cut holes there.
- An opaque shader with a `vertex` function that moves things and `// @no_shadows` is drawn
  unmoved into the depth passes, as before this decision. It has no shadow pipeline, which is
  what the passes go by. Left alone here, since fixing it changes pictures.
- Contact shade is made from the mesh's own depth, so normals a still shader bends do not
  change it.

## The four focuses

Modularity: a game paints per vertex without losing an engine effect. Context: one word, one
table row. Performance: one pipeline fewer per still shader, and no second draw of the ground.
Graphics: contact shade on painted ground.
