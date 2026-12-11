# 0433: Water is a see-through surface that reads the scene copies

Date: 2026-12-11. Status: accepted. Focuses 4 (graphics), 3 (performance), 1 (modularity).
Roadmap package WLD-5.

## Context

A game wants a lake, a pool or a sea: colour that deepens with depth, moving ripples,
reflections of the sky and of probes, what is below bent by the surface, foam where it meets
the shore or a rock, and a tint and fog when the camera dives. REN-9 (decisions 0395 and
0396) already copies the opaque scene's colour and depth for see-through surfaces, and
PHY-11 (decision 0483) already floats bodies in a `FluidVolume` box or a simulated field.

## Options

1. A water renderer of its own: its own pass, its own copies. A second copy of what REN-9
   does, and a second place for every see-through rule (fog, stereo, render scale).
2. A game shader for water. Game shaders do not read the scene copies (decision 0395), and
   every game would write the same one.
3. A component that rides on REN-9: a water draw takes the same pipeline that reads the
   scene, with a water branch in its fragment shader, and its settings in the same storage
   array.

## Decision

Option 3.

- Component `Water { shallow, deep, clarity, refraction, waves, wave_size, wave_speed,
  foam, under_fog, depth }` (engine-core `water.rs`) beside a see-through model, usually the
  `plane` primitive scaled to the water's size. Presentation only: no system reads it, it
  enters no state hash, and a scene without it draws as before.
- The extraction lists a `Water` entity among the see-through ones (with refraction and
  thickness from the water; `Water` wins over a `SeeThrough` on the same entity) and keeps
  its water settings beside it; the settings array holds both, and a flag tells the shader
  which branch to take. So it gets every REN-9 rule for free: the pass is split only on
  frames that have such a surface, and both eyes, render scale and the fog of what is behind
  work the same.
- Shading, in `shaders/water.wgsl` (appended after `see_through.wgsl`):
  - normals: four moving waves of different direction and length (`wave_size`, `wave_speed`,
    strength `waves`), from game time (`ViewU.eye.w`), so a picture at a given tick is the
    same on every machine that draws alike;
  - the lit surface (sun, lights, sky or environment, probes, ray-traced reflections where
    on) with those normals, as any material; its base colour should be dark and its
    roughness low, so what shows is mostly reflection;
  - what is below: the colour copy at a position moved by how much the waves bend the ray
    more than the still surface would (with `refraction`), so still water shows what is
    below in place: a screen-space copy cannot move the whole image consistently past
    objects standing in the water. It is seen through the water for the metres the view ray
    travels in it (from the depth copy):
    light falls off as `exp(-metres / clarity)`, tinted by `shallow`, and `deep` (lit by the
    sun and the ambient light) fills in what is lost;
  - a Fresnel weight (Schlick, water's 0.02) chooses reflection over what is below; without
    an environment or probes the standard surface reflects only flat ambient light, so the
    water adds the sky's colours (`SkyLight`, else the ambient light) by that weight;
  - foam: within `foam` metres of geometry below the surface, broken up by a moving pattern.
- A water draw is drawn from both sides whatever its material says. Seen from below, the
  surface draws what is above it bent and tinted by `shallow`, and past the critical angle
  the deep colour (total internal reflection), with no foam; the scene under the surface is
  fogged as decision 0434 says.
- A water model must blend (base colour alpha under 1, or glTF `BLEND`); on an opaque model
  `Water` does nothing, as `SeeThrough` does.
- Water on a simulated field (WLD-10's `FluidSurface`) is drawn by a game shader, and game
  shaders keep plain alpha (decision 0395): that part waits until game shaders can read the
  scene copies.

## Focuses

Graphics: a water surface with depth, reflections, refraction and foam in one component.
Performance: the cost is REN-9's copies plus one heavier fragment shader on the water's
pixels, and nothing at all without `Water`; measured on a software renderer at 1080p, water
over plain alpha costs about 20 ms per megapixel, copies included (hardware: OWN-1). Modularity: one core component, one shader file,
a few lines in the see-through file. Tokens: ten numbers with defaults; `{}` is a usable lake.
