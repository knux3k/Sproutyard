# 0854: A game's systems read and write weather through the weather seams

Date: 2026-12-24. Status: accepted. On decisions 0850, 0423 and 0608.

## Decision

- `engine-sdk` exports the sky and cloud resources, `TimeControl`, `SkyLight`, both weather
  seams with their value types (`weather_values` is `values_from_units`), and with `weather`
  the flat and per-world components and state.
- It also exports the other time names beside `TimeControl`: `TimeLimits`, `WhilePaused` and
  `TimeSpeed`. `TimeSpeed` differs between machines and is never saved or hashed, so a system
  that changes the world must not read it.
- `WeatherAccess` gains `sample_at` and `paint_area` (the pointer calls).
- `WorldWeatherAccess` gains `paint`: without it a system on a round world could read weather
  and not write it. `sample_at_point` and `paint_at_point` take a point in space.
- A paint through the seam before a world's first pass ends waits in `pending`, because the
  grid is not saved until then. `globe::paint_face`, which writes such a paint into the grid
  at once, is unchanged and still loses it on a save taken before that pass ends.

## Proof

`crates/engine-sdk/tests/game_weather.rs`: a flat paint and read, and a paint under a point
on a round world that survives a save taken before the first pass, with the same hash.
