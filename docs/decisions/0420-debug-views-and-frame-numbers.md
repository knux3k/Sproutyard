# 0420: Debug views and the numbers of one frame

Date: 2026-12-06. Status: accepted. Focuses 2 (context), 3 (performance), 4 (graphics),
1 (modularity). Roadmap package FRM-7.

## Context

An agent cannot look at a lit picture and say why it is dark or slow. It can read numbers
and compare labelled pictures. The renderer already counted draw calls, instances, culled
instances, triangles and lights per frame (`RenderStats`) and could time passes on the GPU
(decision 0103), but only benchmarks read them, and nothing showed the values behind a
picture: base colour, normals, depth, roughness and metallic, lights, cascades, levels of
detail, overdraw or mesh density.

## Options

1. A separate debug shader and pipelines per view. Each view a clean shader, but every lit
   pipeline (material variants, targets, skinned, game shaders, ray tracing) would need a
   second copy, and game shader surfaces would be missing from it.
2. One branch in the lit fragment shader, chosen by bits of the lights uniform's flag word,
   after the surface (game shader hook included) is known and before lighting. Every lit
   pipeline draws every value view with no new pipeline; with the bits at 0 the plain
   picture is unchanged. Overdraw and wireframe need other fixed-function state, so they get
   one pass of their own.
3. Read values back on the CPU from a G-buffer. The forward renderer has no G-buffer;
   adding one for debugging would cost every frame memory.

## Decision

Option 2.

- **Views** (`marionette_render::DebugView`): base colour, normals (`n * 0.5 + 0.5`), depth
  (grey `1 / (1 + d / 10)`, d in metres), roughness (red) and metallic (green), light count
  and level of detail (a nine-step ramp, 8 and more white), shadow cascade (one colour per
  cascade, darker where shadowed, grey outside the maps), overdraw and wireframe.
- **Shader**: `debug_color` in `pbr.wgsl`, code in bits 16 and up of `LightsUniform::count[2]`.
  The level of detail drawn is known per instance only on the CPU: in the level of detail
  view alone, `prepare` adds it above the instance's flag bits (every reader masks them), so
  other frames upload the same instance data as before.
- **Overlay pass** (`renderer/debug_pass.rs`): the static instances the view drew, again,
  with the shadow vertex shader and a constant fragment. Overdraw adds 1/16 grey per fragment
  with no depth test over a black picture; wireframe draws lines (`POLYGON_MODE_LINE`,
  requested when the adapter has it) depth tested with a bias toward the camera over the
  dimmed base colour. A device without line drawing refuses the wireframe view with
  `render.unsupported`. Skinned models are left out of the overlay: their deformed vertices
  live in the deforming pass.
- **Frames**: `DebugView::strip` takes bloom, post effects, render scale, fog, sky,
  environment, probes and ray tracing off the frame and clears cameras to black, so values
  reach the image unchanged. What is drawn and culled stays: a test holds instances, culls
  and triangles equal to the lit frame.
- **Operations**: `observe_screenshot` takes `view` (default `lit`) and sets the renderer
  back to the lit picture afterwards, so a session's next screenshot is lit. New
  `observe_frame` draws one frame (an untimed first frame when the renderer is new, so
  asset loading is not counted) and returns the counts, textures in the renderer's cache with
  GPU bytes (largest first, 8 per page), and GPU milliseconds per pass label (summed when
  several shadow maps share a label) where the device has timestamp queries.

## Consequences

- An agent can tell "dark because the base colour is dark" from "dark because no light
  reaches it" from "dark because it is in cascade 3's shadow", and see overdraw and mesh
  density, without a person looking.
- The lit shader has one more uniform branch per fragment; with the bits at 0 every
  reference image is unchanged.
- Sprites, particles and screen UI draw as usual in debug views; overdraw and wireframe show
  static models only.
- Texture memory counts model textures and sprite or UI images; entity surface textures
  (decision 0401) and camera images are not counted.
