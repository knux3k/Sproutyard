# 0380: Clustered point and spot lights

Date: 2026-12-03. Status: accepted. Focuses 3 (performance) and 4 (graphics). Roadmap
package REN-1.

## Context

The lit shader read point and spot lights from 16 fixed slots of the lights uniform
(`MAX_LOCAL_LIGHTS`), filled with the first 16 lights by entity id. Every pixel looped over
all 16. A street, a dungeon with torches or a ship interior passes 16 at once, and which
lights win was an accident of ids.

## Options

1. A bigger uniform array (64 or 256 slots), every pixel loops over all of them. Simple, but
   the cost grows with every light on every pixel, and the uniform size limit (64 KB) caps it.
2. Deferred shading. Many lights for little cost, but it replaces the forward renderer,
   loses multisampling and transparent surfaces, and changes every reference image.
3. Clustered forward: the view is cut into a grid across the screen and through depth, each
   cell gets the list of lights that reach it, and the lit shader loops over its cell's list.
   Lights stay forward-shaded, so multisampling, see-through surfaces, game shaders and
   stereo keep working.
4. The same grid in world space. Needs no per-view data, but cells far from the camera are as
   small as near ones (wasted) or near cells too big (no culling).

## Decision

Option 3, built on the CPU (`crates/marionette-render/src/renderer/light_lists.rs`).

- Grid per view: 16 by 9 tiles across the screen, 24 slices through depth, spaced by the
  logarithm of view depth between the camera's near plane and the farthest light. An
  orthographic view has one slice. Each view keeps its own grid (both eyes, probe faces), and
  the view uniform carries where its grid starts and its slice scale (`ViewU::cluster`).
- Binning: each light's bounding sphere (for a spot light, the sphere around its cone) is
  projected to a screen rectangle and a depth range; the light goes into every cell in that
  box. Lights outside every view are culled first. A counting pass then a fill pass, into
  arrays reused across frames; no allocation in a steady frame.
- GPU data: two read-only storage buffers in group 1. Binding 11 holds the frame's lights in
  priority order (position and range, radiance and cone, direction, shadow layer, shadow
  fade); binding 12 holds one word per cell (first index and count) followed by the index
  lists. The shader picks the cell from the fragment's world position and the view's
  view-projection, so render scale, foveation and stereo need nothing more.
- Priority: brightness over squared distance from the first view's eye, ties by entity id.
  It orders the light buffer, decides which lights stay when a cell or the frame is full, and
  which lights ray-traced reflections see (the first 16).
- Soft caps: 255 lights per cell, 4,096 lights per frame, 1,048,576 list entries per frame.
  What does not fit is dropped from the least important end and counted in
  `RenderStats::light_overflow`; `RenderStats::local_lights` counts the lights drawn.
- Scenes with 16 or fewer point and spot lights keep the uniform path exactly as before: the
  same pixels and the same cost, no grid built. The clustered path takes over from the 17th
  light. Both paths call the same attenuation code, so a scene that crosses 16 changes by
  rounding only.

## Focuses

- Modularity: one new file (`renderer/light_lists.rs`) and one call in the pass list; game
  shaders keep reading lights through the functions of decision 0706, which now include
  clustered lights.
- Token use: nothing new to learn for a scene author; `PointLight` and `SpotLight` lose their
  limit and the light skill says to keep ranges tight.
- Performance: no change for 16 or fewer lights; above that the cost per pixel follows the
  lights that reach it. Grid building is CPU work proportional to the cells each light covers.
- Graphics: night streets, torch-lit halls and ship interiors light every lamp.

## Consequences

- Cost per pixel follows the lights that reach it, not the lights in the scene.
- `MAX_LOCAL_LIGHTS` (16) now means the size of the uniform path, not a limit on lights.
- The view uniform grew by one vector (160 bytes, within its 256-byte slot); shaders that
  read both eyes as an array declare the same struct.
- Shadow selection over many lights is decision 0381.
