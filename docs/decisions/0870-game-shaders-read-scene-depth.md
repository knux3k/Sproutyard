# 0870: Blended game shaders may read the depth of the opaque scene behind them

Date: 2026-12-24. Status: accepted. On decisions 0181, 0395 and 0596 (REN-13's soft particles).
Focuses 4 (graphics), 1 (modularity, custom code), 3 (performance).

## Problem

A blended surface drawn by a game shader (water, fog sheets, force fields) ends in a hard
line where it cuts through the ground, because it cannot know how far the opaque scene
behind each of its pixels is. The engine already draws a depth copy of the opaque half of a
view for soft particles and see-through models (decision 0395), but no game shader could read
it: game shaders use all four bind groups, and with the engine's own images in groups 0 to 2
a fragment stage already reads the 16 sampled textures WebGPU and phones allow.

## Decision

- A new option line, `// @scene_depth`, for blended shaders only (an opaque one draws before
  the copy exists: a parse error). It gives the shader `game_scene_depth` (group 3, binding 10)
  and `scene_gap(p)`: meters along the eye ray from the point `p` of the surface (such as
  `i.world_pos`) to the opaque scene behind it, `SCENE_GAP_NONE` (1e9) where only the sky is
  behind. The pixel comes from projecting `p`, so it reads the same with any number of samples
  and at any render scale (the copy is the world image's size, one sample).
- The depth takes `tex3`'s place, so such a shader has three texture slots; a material that
  gives a fourth texture is an error, and so is `// @texture tex3`. This keeps every stage at
  16 sampled textures.
- A frame that draws such a shader splits its world pass as soft particles do (a depth-only
  split when nothing reads the colour). Each frame, per view image and per such material, the
  material's group 3 is made once more over that view's copy; draws pick it by the address of
  their own group. Where no copy is drawn (probe captures) the group holds one far texel, so
  the surface draws whole.
- Skinned draws of such a shader use the standard skinned shader: their per-frame groups do
  not carry the copy.

## Cost

Nothing for a frame without such a shader: no option, no split, no group, no texture (the far
texel is made with the first material that needs it). A frame with one pays what soft
particles pay: the opaque models' depth drawn again into the copy, one more pass, and a group
per such material and view image. In a headset that draws both eyes in one pass (decision 0285), decision 0872 keeps it one
pass with a two-layer copy; on its own, this split took a pass per eye.

## Checks

`crates/engine-render/tests/game_shader_scene_depth.rs` (drawn; fails without a GPU under
`SPROUTYARD_REQUIRE_GPU=1`): a sheet 0.1 m in front of a wall fades more the longer its fade,
at 4 and 1 samples, is whole past its fade and with only sky behind (the same picture as a
shader without the option), draws the same picture twice, fades into bloom's float target and
at render scale 0.5; a frame without the option draws fewer calls (no copy); each eye of a
headset fades, with a pass per eye even where one pass was asked. Run on Vulkan with the
WebGPU default limits, which the phone build uses as well; the first build of the option broke
the 16-texture limit there, which is why the depth took `tex3`'s place. The engine has no GL
backend, so GLES is not checked.
