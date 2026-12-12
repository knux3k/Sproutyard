---
name: sproutyard-light-scene
description: Light a Sproutyard 3D scene with opt-in looks (shadows, lights, sky, HDR environment, probes, ray tracing, bloom, fog) and check a screenshot. Use when a scene looks flat, dark or washed out, or needs lamps, reflections or atmosphere.
---

# Light a scene

Every look is opt-in scene data: nothing changes until a component or resource is added, so
existing scenes and reference images stay as they were. Add one thing, measure it (below),
then add the next. `project_schema` with a type name gives its exact fields.

## Order that works

1. Sun: one `DirectionalLight` entity. The lowest id is the one that casts shadows.
2. Resource `Shadows`: sun shadows over a square `distance` meters around the camera; keep
   it small, detail is spread over it. Far views: `ShadowCascades` (`count` 2-4, `far` m).
3. Ambient: resource `SkyLight` (sky colour from above, ground colour from below) instead of
   flat `AmbientLight`. Reflections on shiny surfaces: resource `Environment` (`image`
   empty builds one from the sky colours; or a 2:1 PNG, or `.hdr` / `.exr` with real sun
   brightness: then keep its sun small or lower `intensity` beside a `DirectionalLight`).
   Shiny floors and walls that mirror nearby objects: a `ReflectionProbe` entity
   (`extent` = half the room, at most 4), captured when the scene changes.
   Dark corners and contact under props: resource `AmbientOcclusion` (`radius` m,
   `intensity` about 1, `quality`).
4. Resource `ToneMapping`: bright light rolls off instead of clipping at white. Add it
   before judging brightness; re-tune lights after.
5. Local lights: `PointLight` (lamp, torch) and `SpotLight` (flashlight), as many as the
   scene needs: a pixel pays only for the lights whose `range` reaches it, so keep ranges
   tight. `CastShadows` only on the few that matter: a spot light costs one shadow map, a
   point light six, at most 24 per frame (the nearest and brightest win). `bench` reports
   `local_lights` and `light_overflow`.
6. Glow: `Emissive` on screens, lava, lit windows (lights nothing else), then
   resource `Bloom` so light above `threshold` spills. Bloom needs `ToneMapping` to look right.
7. Resource `Fog` for depth (camera `clear_color` = fog colour); `FogHeight` lays it low.
   Fire, smoke, sparks: `ParticleEmitter` and its parts (page `particles.md`).
   Mood, lens and post shaders: page `post-effects.md`. Sky, sun, stars, time of day,
   clouds, rain, snow: page `sky.md`. Marks, blob shadows: `decals.md`. Glass, water: `glass.md`.
8. Optional, top quality: resource `RayTracing` (`shadows`, `reflections`, `max_roughness`,
   `sun_size_degrees`). Without ray queries (and on DX12) the fallback draws (shadow maps,
   probes: keep them in the scene); `SPROUTYARD_RAY_TRACING=0` forces it.

## Measure first, look second

1. `sproutyard op observe_look '{"scene": "scenes/main.scene.json"}' --json`: brightness,
   clipped shares, main colours, pixels and contrast per entity, text size and contrast.
   Fix each `warnings` code: `look.black_frame` (no light reaches the view),
   `look.blown_out` (`ToneMapping`, dimmer lights), `look.flat_colour` (nothing in view),
   `look.tiny_object`, `look.low_contrast`, `look.text_too_small` (thresholds: `limits`).
2. Pass a screenshot from before a step as `reference`: `changed.regions` says what moved.
3. A picture only for what numbers cannot say: `observe_screenshot` with `views` (`lit`,
   `base_colour`, `light_count`, ...; cameras, ticks) draws one labelled sheet.

## Materials

`Material` overrides a model (`base_color`, `metallic`, `roughness`); metal needs
`Environment` to reflect. glTF models keep their textures without one. `Tint { color }`
multiplies a model's colour and keeps its textures. `MaterialTextures` textures a built-in
shape; `WorldTiling { metres }` keeps tiles square on a stretched box.

## Cost

Each look costs frame time, shadows and bloom most; in VR every view pays again. Measure
it (skill `sproutyard-find-slowdown`) and drop what the budget cannot carry: shadowed local
lights first, then bloom, then `AmbientOcclusion`. Probes cost nothing after capture.

A scenario `image` reference (skill `sproutyard-test-game`) keeps the look from changing.
