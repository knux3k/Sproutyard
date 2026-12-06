# 0414: Render layers

Date: 2026-12-06. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity).
Roadmap package FRM-3.

## Context

With several cameras (decision 0413) a game needs some models seen by one camera only: a
first-person weapon drawn by its own camera over the world so it never sinks into a wall,
markers only the minimap shows, a model hidden from a mirror.

## Options

1. A layer mask per instance and per view in the shaders, tested in the vertex shader.
   Touches every shader, the instance layout and the game shader contract.
2. Group draws by layer mask on the CPU and let each view skip the draws its mask does not
   share. No shader change; a frame whose models all have the same mask groups exactly as
   before.

## Decision

Option 2.

- `RenderLayers { mask }`: on a model, the layers it is in (without one: layer 0, mask 1);
  on a camera, the layers it sees (without one: all). A camera draws a model when the masks
  share a bit.
- The mask is the last field of the static draw group key and the skinned group key, so a
  frame without `RenderLayers` makes the same groups in the same order. Each view's pass
  (`At::layers`) filters draw calls and skinned calls; the depth prepass does the same.
- Shadow maps draw every layer: a model one camera does not see still casts. Sprites,
  particles, world panels, bulk draws and screen UI have no layers and are seen by every
  camera.
- A camera alone with a mask other than all goes through the camera views path (decision
  0413) so its mask applies; without masks nothing changes.

## Consequences

- The weapon in `examples/cameras-monitor.scene.json` is drawn by a second camera at the
  same place over the first (clear alpha 0, near plane 0.01); the test
  `a_weapon_on_its_own_layer_does_not_clip_into_the_wall` measures the part a door post hides
  when the same weapon is in the world's layer.
- Models of different masks never share an instanced draw, so a scene that gives many masks
  to copies of one model costs a draw call per mask.
- Culling is shared by the views: an instance inside any view's frustum counts as seen for
  every view whose layers include it.
