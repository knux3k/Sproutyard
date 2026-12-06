# 0393: Sky and time of day

Date: 2026-12-06. Status: accepted. Roadmap package REN-8. Focuses 4 (graphics), 1
(modularity), 3 (performance), 2 (context).

## Context

The background was the camera's clear colour or an `Environment` image, and `SkyLight` two
ambient colours. Nothing in a scene changed with the hour, the sun was a light an author
pointed by hand, and a game could not draw its own sky without a dome model and a game
shader. Outdoor games need a sky that follows the sun, a sun that follows a clock, and
ambient and reflected light that follow both.

## Options

1. Fields on `Environment` or `SkyLight`. Changes promised resources (COMPATIBILITY.md) and
   every scene that has them.
2. Two new resources: `Sky` (how the background looks) and `TimeOfDay` (a clock that turns
   the sun). Each works without the other.
3. A full physically based atmosphere with precomputed scattering tables (transmittance,
   multiple scattering, sky view lookup). The best looking, but several compute passes and
   textures to keep in step in mono, stereo and probes; a later package can swap it in behind
   the same resource.

## Choice

Option 2.

- `Sky { kind, zenith, horizon, ground, haze, sun_size_degrees, stars, shader, intensity }`
  with `kind` one of `Gradient`, `Atmosphere`, `Shader`. Presentation: no system reads it.
  - `Gradient`: `zenith` overhead, `horizon` at the horizon, `ground` below, dimmed by how far
    the sun is below the horizon.
  - `Atmosphere`: single scattering in closed form: Rayleigh optical depths per channel and a
    grey Mie part that `haze` thickens, through the air mass of the view and of the sun (one
    `exp` each, no ray march), a sun disc tinted by the air it crosses, twilight that fades
    with the sun's depth below the horizon, a night colour and stars. The same function runs
    in WGSL for the background and in Rust for the environment light (decision 0394), so
    they agree.
  - `Shader`: the game's WGSL `sky(i: SkyIn) -> vec3<f32>` is drawn as the background
    (decision 0394).
  - The sun is the first `DirectionalLight` (lowest entity id), as for shadows and height
    fog; without one the sky uses a fixed afternoon sun.
- `TimeOfDay { hours, day_length_seconds, latitude }`: simulation state. A system in
  `Stage::Logic` (after scripts, so a script that sets `hours` sees the result the same
  tick; stopped while paused) adds `24 * dt / day_length_seconds` to `hours`, wraps at 24,
  and writes the direction and colour of the first `DirectionalLight` (by scene id).
  `day_length_seconds` 0 stops the clock. The sun's path is that of an equinox day at
  `latitude` (rises due east at 6, highest at 12 toward the equator); the light's colour is
  the sun's transmittance through the air mass (white at noon, orange low down), fading out
  at 3 degrees below the horizon, where the same light turns into a dim blue moon opposite
  the sun, so shadows never jump while bright. `illuminance` stays as the author set it (the
  brightness at noon). Math is `libm` (determinism rules), so hashes agree on every machine.
- A scene without the two resources draws and hashes exactly as before.

## Focuses

Graphics: an outdoor look that changes through the day from three resources. Performance: the
background is one full-screen triangle with a few `exp` per pixel, drawn after opaque models
(only uncovered pixels run it); nothing runs without `Sky`. Modularity: a game sky shader
replaces the look without forking the renderer. Context: two small resources, one skill
paragraph.
