# 0608: Weather a world carries, carried round the sphere; crowds on round worlds

Date: 2026-12-11. Status: accepted. Package PHY-15.

## Context

The weather (WLD-14, decision 0423) is one resource, a flat grid. On a round world it stops
at a face, and a planet and its moon cannot each have weather. Crowds (NAV-5) walk a round
`NavSurface`, but their bands and arrivals were never checked there.

## Decision

- **`WorldWeather {cells, recipe, seed, period}`** on the entity that has `RoundWorld`; its
  state `WorldWeatherState` is a component on the same entity (scene data: saved, hashed,
  restored with it). Each world in a scene carries its own; the world's centre is its
  entity's translation. The `Weather` resource stays the form for one flat world, and both
  can be in one scene.
- **The grid wraps the six faces** in the face strip at its own cell count (`cells` a face
  side, up to 256). A pass is the flat pass: the same slow-system rows, the same cell rule
  (`step::local`, moved out of `Pass::row` without changing a bit), every row reading only
  the finished grid.
- **Upwind on the sphere**: the prevailing wind is a turn of the whole sky about one axis,
  set so it blows `recipe.wind` over the top of face 2 (+Y); a cell's departure point is its
  direction turned back by that, then moved back along the pressure centres' wind, then
  found on whichever face it lies. Its four nearest cells come through `across_cell`, so a
  front crosses edges and corners without a seam, and the stored wind (mm/s along the
  cell's own face axes) turns with the faces. Centres hold strip millimetres, turn with
  the sky and are made on a random face; on a sphere none leaves the map, so they end only
  by age.
- **One slow system for every world** (`weather.worlds`): its units are the strip rows of
  each world in scene id order, so one cursor serves them all. Every world in a scene takes
  the same `period` (a different one is refused with `weather.settings`).
- **Reads per face**: `globe::sample_face`, `sample_at`, `totals`, `worlds`, and
  `weather_read` with `world` and `face`. Paints are circles on a face
  (`globe::paint_face`), queued to the end of the pass like flat paints.
- **Not for world weather yet**: `WeatherWatch` events, driving the global `Wind`, the
  `WeatherAccess` hook (fluids and scripts read the flat resource), `weather_set`.
- **Crowds**: bands are already measured through space from stream anchors on a round world
  (WLD-15's cells), so they cross face edges; flow fields are the `NavSurface`'s cube grid,
  whose ground probe reads terrain colliders on every face. One fault fixed: arrival measured
  distance across the row's up, and the far side of a sphere lies straight below a row, so
  every row "arrived" at once. On a round surface arrival is now the distance through space.
- **Crowd cost, the 10% target not met** (`crowd_round_budgets`, 4 cloud cores): the 10,000
  rows of `nav-crowd-10k` on a planet of radius 1 km, crossing at a cube corner, about 2,300
  rows in band 0 to the flat crowd's 2,000: 2.8 to 3.1 ms to 2.1 to 2.2 (1.3 to 1.5 times).
  Each row finds its cube-map cell (two searches over the cell bounds) and its up vector
  every tick in NAV-5's `NavSurface`; that is the next thing to make cheaper, held at 1.7
  times and 4 ms until then. Update: decision 0954 made it cheaper and holds a count of
  instructions in place of the 1.7 times.

## Focuses

Modularity: weather a world entity carries, no new resource. Context: two components and two
fields on one operation. Performance: a world's pass costs about as a flat grid of the same
cell count plus a few trigonometric calls a cell. Graphics: none.
