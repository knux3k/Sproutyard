# 0423: Weather as a coarse integer field moved in slices

Date: 2026-12-09. Status: accepted. Focuses 1 (modularity), 2 (tokens), 3 (performance).
Roadmap package WLD-14.

## Context

Games with large simulated worlds want to know where it rains, which way the wind blows and
how warm it is, to fill rivers (fluids, decision 0719), sway grass, drive sound or grow crops.
The sky (REN-8) turns the sun; nothing says what the air does. The answer must be the same on
every machine and thread count, saved with the world, cheap on a 256 km map, and must not
decide what rain does: that is the game's rule.

## Options

1. Weather as presentation only (particles and clouds from a timer). Cheap, but two machines
   disagree and a game rule (a flood, a crop) cannot read it.
2. A full fluid atmosphere (pressure solve, layers). Far beyond the budget of 0.2 ms a tick
   and tuned by people who know meteorology, not by an agent in a few tokens.
3. A coarse 2D grid of whole numbers per cell, moved by a slow system (CORE-10): wind from a
   prevailing wind plus seeded pressure centres, cloud, wet air and warmth carried by that
   wind, rain where cloud is thick. Readable, deterministic, and its cost set by the game.

## Decision

Option 3, in the optional crate `engine-weather` (agent feature `weather`, not default).

- Resource `Weather { cell_m, size, origin, recipe, seed, period }`: cells of whole metres
  (default 1 km) from the corner `origin` (whole metres) in the XZ plane, `size` cells along X
  and Z (at most 1024 by 1024), a recipe file (`*.weather.json`, "" for the built-in temperate
  one: prevailing wind, pressure centres, base warmth and wetness, how fast air wets, clouds
  form and rain falls, and `time_scale`, weather seconds per game second) and the ticks one
  pass takes.
- Per cell six `i32`: wind along X and Z in mm/s, cloud cover in thousandths, rain or snow as
  liquid water in nm/s (snow where the warmth is at or below 0), warmth in hundredths of a
  degree C and humidity in thousandths. Whole numbers are what is saved and hashed; the step
  between them uses `+ - * /` on `f64` and rounds, so every machine gets the same bits.
- One pass reads the last finished grid and writes the next one, row by row: the slow system
  `weather` hands out a strip of rows per tick (`size.z / period`). Each new cell is a pure
  function of the finished grid and the pressure centres, so slices, threads and order cannot
  change a bit. When the last row is done the grids swap, the centres move with the
  prevailing wind (one that ends or leaves the map is replaced by one drawn from the seed),
  watched cells raise their events and painted changes queued during the pass apply.
- Wind at a cell is the prevailing wind plus the turn around each centre (lows turn one way,
  highs the other, falling off as `r^2 / (r^2 + d^2)`). Wet air relaxes toward a background
  from seeded layered noise (CORE-8); above a threshold, lowered under lows, it becomes cloud;
  cloud above `rain_at` rains and thins. Warmth relaxes toward the recipe's base plus the day
  (from `TimeOfDay` when the scene has one: warmest at 14:00, a straight line between) less
  the shade of cloud.
- State in the scene and save: `WeatherState { pass, row, spawned, centres, pending, rows }`.
  `rows` holds the finished grid as text (one string per 16 rows, base64 of zigzag LEB128
  deltas), written only when the world is read as a scene (`BeforeExtract`), not every tick.
  The rows of a pass done so far are not saved: a load computes them again from the finished
  grid, which gives the same bits because the finished grid does not change during a pass
  (paints wait for its end, `pending`).
- The module adds no water and harms nothing. The global `Wind` of PHY-7 is written at the
  main anchor (PR 306): once per pass, from the cell under the lowest-id enabled camera (the
  middle of the grid without one), and only in a scene that has a `Wind` resource, so weather
  never adds wind to a scene on its own. `strength` is the cell's speed in m/s and
  `direction` its heading (kept in dead calm); the game's `gustiness` is kept. A camera off
  the map leaves `Wind` as it is. Other modules may still ask per cell through
  `WeatherAccess::wind`.

## Consequences

- Cost grows with cells per tick, which the game sets with `size` and `period`, never with
  entities. A scene without `Weather` gets no slow system, no state and no hook: its hash
  and drawing do not change.
- Coarse by design: a front is as sharp as a cell or two, and the carrying smears it over
  hundreds of passes. Games that need a sharp squall paint it (`weather_set`).
- Reads and operations: decision 0424.
