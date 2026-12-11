---
name: sproutyard-light-scene
description: Light a Sproutyard 3D scene with opt-in looks (shadows, lights, sky, HDR environment, probes, ray tracing, bloom, fog) and check a screenshot. Use when a scene looks flat, dark or washed out, or needs lamps, reflections or atmosphere.
---

# Light a scene

Every look is opt-in scene data: nothing changes until a component or resource is added, so
existing scenes and reference images stay as they were. Add one thing, take a screenshot,
look, then add the next. Use `project_schema` with the type name for exact fields.

## Order that works

1. Sun: one `DirectionalLight` entity. The lowest id is the one that casts shadows.
2. Resource `Shadows`: sun shadows over a square `distance` meters around the camera. Keep
   `distance` small: shadow detail is spread over it. For far
   views add `ShadowCascades` (`count` 2-4, `far` meters): sharp near, still present far.
3. Ambient: resource `SkyLight` (sky colour from above, ground colour from below) instead of
   flat `AmbientLight`. For reflections on shiny surfaces add resource `Environment`
   (`image` empty builds one from the sky colours; or a 2:1 equirectangular PNG, or a
   Radiance `.hdr` / OpenEXR `.exr` that keeps real sun and sky brightness). With a
   `DirectionalLight` for the same sun, keep the image's own sun small or lower `intensity`.
   Shiny floors and walls that mirror nearby objects: a `ReflectionProbe` entity
   (`extent` = half the room, at most 4), captured when the scene changes.
   Dark corners and contact under props: resource `AmbientOcclusion` (`radius` m,
   `intensity` about 1, `quality`).
4. Resource `ToneMapping`: bright light rolls off instead of clipping at white. Add it
   before judging brightness; re-tune lights after.
5. Local lights: `PointLight` (lamp, torch) and `SpotLight` (flashlight), as many as the
   scene needs: a pixel pays only for the lights whose `range` reaches it, so keep ranges
   tight. Add `CastShadows` only to the few that matter: a spot light costs one shadow map,
   a point light six, at most 24 maps per frame; past that the nearest and brightest get
   them and the rest fade out. `bench` reports `local_lights` and `light_overflow`.
6. Glow: `Emissive` on screens, lava, lit windows (lights nothing else), then
   resource `Bloom` so light above `threshold` spills. Bloom needs `ToneMapping` to look right.
7. Resource `Fog` for depth (camera `clear_color` = fog colour); `FogHeight` lays it low.
   Fire, smoke, sparks, rain and snow: `ParticleEmitter` and its parts (page `particles.md`).
   Mood, lens and post shaders: page `post-effects.md`. Outdoor sky, sun and stars,
   time of day, clouds, rain, snow: page `sky.md`. Marks, blob shadows: `decals.md`. Glass, water: `glass.md`.
8. Optional, top quality: resource `RayTracing` (`shadows`, `reflections`, `max_roughness`,
   `sun_size_degrees` for soft sun edges). Cards without ray queries (and DX12) draw the fallback
   (shadow maps, probes) automatically; `SPROUTYARD_RAY_TRACING=0` forces it. Keep
   `Shadows` and probes in the scene so the fallback looks right.

## Look at it

`sproutyard op observe_screenshot '{"scene": "scenes/main.scene.json", "size": "1280x720"}' --json`
returns a PNG path: open it. Compare before and after each step.

## Materials

`Material` overrides a model with `base_color`, `metallic`, `roughness`. Rough, non-metal
surfaces read as matte; metal needs `Environment` to have something to reflect. glTF models
keep their own textures and emissive maps when no `Material` is set. `Tint { color }`
multiplies a model's colour and keeps its textures. `MaterialTextures` textures a built-in
shape (PNG or `builtin:` paths, `tiling`, `offset`, occlusion); add `WorldTiling { metres }`
so a stretched box keeps square tiles.

## Cost

Each look costs frame time, shadows and bloom most; in VR every view pays again. After
lighting a scene, measure it (skill `sproutyard-find-slowdown`) and drop what the budget
cannot carry: shadow-casting local lights first, then bloom, then `AmbientOcclusion`. Ray tracing adds about
0.7 ms per 1080p view on an RTX 2080 class card; probes cost nothing per frame after capture.

## Checks

A scenario with an `image` reference keeps the look from changing by accident
(skill `sproutyard-test-game`).
