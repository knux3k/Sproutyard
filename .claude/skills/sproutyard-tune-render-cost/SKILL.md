---
name: sproutyard-tune-render-cost
description: Lower a game's frame cost or raise image quality with level of detail, render scale, foveation, anti-aliasing and culling. Use when GPU wait or triangles dominate a frame, a headset misses 90 Hz, or edges look jagged.
---

# Tune render cost

Measure before and after every change with a release build on the real target GPU
(skill `sproutyard-find-slowdown`): `sproutyard bench <scene> --headset --frames 600 --json`.
Keep a change only if the number improved and the picture is still acceptable to the owner.
Every control below except culling is off by default and set per scene with `resource_set`.

## What each control does

| Control | Pixels | Use when |
| --- | --- | --- |
| Frustum culling | identical | always on; compare with `bench --no-cull` |
| `OcclusionCulling` | identical | indoors, towns: walls hide most of the scene; `instances_occluded` says what it hid |
| `LevelOfDetail` | far parts slightly simpler | many detailed models (64 triangles or more each) far from the camera |
| `TextureCompression` | near identical (BC7) | many or large textures; a quarter of texture memory and bandwidth |
| `RenderScale` below 1 | softer | GPU wait dominates and shading per pixel is heavy |
| `RenderScale` above 1 | cleaner edges | spare GPU time and shimmering edges |
| `Foveation` | edges of the view, headsets only | heavy shading in a headset |
| Single-pass stereo | identical | automatic for two-eye renders and headsets (the `xr` report's `stereo`) where the device has multiview; compare with `SPROUTYARD_SINGLE_PASS_STEREO=0`; bloom, render scale and UI fall back to a pass per eye |
| `--msaa 4` | anti-aliased edges | default; keep it |
| `AntiAliasing` | softer cut-out edges, calmer highlights, FXAA at 1x | jagged leaves or fences, sparkling metal, 1x presets (page `edges.md`) |
| `FrameInterpolation` | smooth motion, one tick behind | screens faster than the tick rate, slow motion; `MotionSnap` for teleports a script makes |

## Steps

1. Read `render` in the bench output: `instances`, `culled`, `triangles`, and the phase
   medians. If `record` or `extract` dominate, the cost is on the CPU: these controls will
   not help (reduce entities or use `JobDraw`). `observe_frame` gives the same counts for
   one frame, plus texture bytes and GPU ms per pass.
2. See where the cost is: `observe_screenshot` with `view` `lod` (dark blue full detail,
   blue, cyan, green), `overdraw` (brighter = more layers), `wireframe`, `light_count`
   (8+ white) or `shadow_cascade` (red, green, blue, yellow, grey none). Also
   `base_colour`, `normals`, `depth` and `roughness_metallic`.
3. Many triangles far away: add level of detail.
   `sproutyard op resource_set '{"scene": "scenes/main.scene.json", "resource": "LevelOfDetail", "value": {"medium_below": 0.2, "low_below": 0.06, "hide_below": 0.0}}'`
   Sizes are a part's diameter as a share of screen height. A small `hide_below` (0.004)
   drops tiny far parts.
4. GPU-bound with heavy shading: try `RenderScale` with `{"scale": 0.75, "sharpness": 0.3}`.
   It adds one full-screen pass, so it only pays when the world pass is expensive; in light
   scenes it can be slower. Measure.
5. Headset mode with heavy shading: `Foveation` with `{"inner_radius": 0.7}`. Never on a flat
   screen (edges look stair-stepped up close).
6. Many or large model textures (VRAM or bandwidth bound): `TextureCompression` with
   `{"normal_maps": true}`. The first load encodes each texture (about 0.1 to 1 s per 2K
   texture), later loads read a per-user cache.
7. Re-run the bench with the same seed and frames; record both numbers.

## Traps

- Turning `LevelOfDetail` on, or `TextureCompression` on or off, in a running scene reloads
  models once (a hitch).
- Skinned and morphed models are not culled and keep full detail.
- UI is never scaled or foveated.
- A software GPU (lavapipe, WARP) says nothing about these controls' real cost.
