# 0901: A scaled headset's eyes see in world metres

Date: 2026-12-25. Status: accepted. Fixes decision 0447 (view scale) on the OpenXR path of
decision 0190. Focuses 4 (graphics), 1 (modularity: one rule for window and headset).

## What was wrong

`ViewScale` multiplies a camera's near and far planes in `extract` (0447), so a viewer ten
times the world's size keeps a near plane of the same size to them. The window path uses
them with a view matrix in world metres: right. The headset path (`engine-openxr`) built
each eye as `rig * scale * height * eye pose` and inverted that, so its view space was in
room metres, but it took the near and far planes `extract` had already multiplied. At scale
10 a 0.05 m near plane cut 0.5 m of real room, at 200 it cut 10 m: hands and close ground
vanished. Every other reader of the eye's view measured in room metres too: shadow cascade
splits (cascade reach in world metres against room depth), the clustered light and decal
slices (world radii against room depth) and detail levels (world radii over room depth), so
a small viewer lost lights and detail early and a large one paid for too much.

## Units of each path (traced)

- Window: view = inverse of the camera's world placement (no scale), depth in world metres;
  near and far are the camera's times `ViewScale`, world metres. Unchanged.
- Simulation: `engine-xr` places the head camera at `rig + scale * (pose + height)` with no
  scale in its transform and gives it the rig's `ViewScale`, so a window or shot of the head
  camera is the window path. Unchanged.
- Headset, before: eye = `rig * S(scale) * T(height) * pose`; view space in room metres; near
  and far in world metres. Mismatched by the scale.
- Headset, now (`PlaySpace::eye`, `eye_view`): eye = `rig * T(scale * height) *
  R(pose) T(scale * pose position)`, the same place and turn without the scale, so view
  space is in world metres and the near and far planes from `extract` are right. At scale 1
  and for an untracked camera the eye is the same matrix product as before.

## Decision

- The view scale moves the eyes (eye distance, height), never the view matrix. Near and far
  stay as `extract` gives them, so the window and the headset share one rule and every
  reader of the view, depth or planes sees the units it sees in a window.
- Chosen over dividing near and far by the scale in the headset: that fixes the planes but
  leaves cascades, light slices and detail levels in room metres, each needing its own fix.

## Checked

Fixed by the same change (they read the eye's view matrix): sun shadow cascade splits and
reach (`cascade_view_projs`), clustered light and decal slices (`light_lists`), detail levels
and hiding of small things (`Culler` projection scale over view depth). Found fine (world
positions from `inv_view_proj`, ratios, or screen space): fog and height fog, soft particles,
depth of field, ambient occlusion radius, cloud shadow detail, occlusion culling, the single
shadow map, reflection probe range (the frame camera's far, world metres), render scale and
foveation (screen space), the comfort vignette. The headset path sends no depth layer to
OpenXR and does no reprojection of its own. Tests: `engine-openxr` `eye_tests` (planes and
depth at scale 1, 10 and 200 against the window view, and a GPU draw of a hand 0.15 room
metres from the eyes), each failing on the old eye matrix.

## Consequences

- A game that shrank its near plane to see its hands in a scaled headset must remove that:
  the near plane now means the same as in a window.
- Not yet worn on a real headset at a scale other than 1.
