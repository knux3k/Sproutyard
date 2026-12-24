# Wind, cloud, rain and warmth: the weather field

Weather over a large world is one resource, `Weather`: a coarse grid of whole numbers per
cell, moved a strip of rows per tick (decision 0423). It needs the engine part `weather` (on
in the `sproutyard` tool; a game adds it to its engine features). It is not drawn yet.

- Add it with `resource_set` `Weather`: `cell_m` (whole metres, 1000 is usual), `size`
  {x, z} cells (up to 1024 each), `origin` {x, z} whole metres (corner of cell 0, 0),
  `recipe` (a `*.weather.json` beside the scene, "" built-in), `seed`, `period` (ticks one
  pass over every row takes; 16 on a 256-row grid is 16 rows a tick, about 0.25 ms).
- Recipe keys, every one optional: "time_scale" (weather seconds per game second), `wind`
  [x, z] m/s (prevailing; it moves the pressure centres), `centres` (0 to 64), `centre_hpa`,
  `centre_radius_m`, `centre_life_s`, `turn`, `temperature`, `day_swing` (needs
  `TimeOfDay`), `cloud_shade`, `humidity`, `humidity_noise`, `noise_m`, `condense`, `lift`
  (lows make cloud), `rain_at`, `rain_rate`, and the rates `warm_rate`, `wet_rate`,
  `condense_rate`, `drain_rate`, `clear_rate` (fractions per weather second).
- Read with `weather_read`: size, passes, totals (mean cloud, rain m3/s, raining cells,
  mean warmth); `points` [x, z] give wind m/s, cloud 0-1, rain mm/h, warmth C, humidity
  0-1, snow; `rect` {x, z, cell_m, nx, nz} gives one `quantity` per read cell in grid units:
  wind_x, wind_z mm/s, cloud, humidity thousandths, temperature hundredths of a C (means),
  rain mm3/s (a sum, so any cell size gives the same total: what a fluid game turns into
  sources, 1000 mm3 = 1 cm3).
- Paint with `weather_set`: a circle (`at`, `radius`), a `rect`, a front (`line` [x0, z0, x1,
  z1] and `width`) or everything; `wind`, `cloud`, `rain`, `temperature`, `humidity`. While a
  pass is under way the paint waits for its end. Wind and rain are worked out again each
  pass: paint cloud and humidity to make rain.
- Hold warmth (decision 0801) to warm or cool a world without repainting it: `weather_set`
  `warmth_shift` (C, everywhere) and `warmth` (C, the cells of the area); both are kept
  (`WeatherWarmth`, or `WorldWeatherWarmth` with `world` and `face` on a round world, a
  circle or everything) and added to the warmth cells relax toward each pass. -50 to 50 C.
  `weather_read` shows `warmth_shift`. Scripts: `engine.weatherWarmth("shift" | area,
  celsius, world?, face?)`. Error: `weather.warmth`.
- Watch: `WeatherWatch` {`quantity`, `above`} on an entity with a position raises
  events of kind weather_above and weather_below when its cell crosses the line.
- Scripts: `engine.weatherSample(x, z)`, `engine.weatherRead(quantity, x, z, cellM, nx, nz,
  out?)`, `engine.weatherSet(area, values)`.
- What rain does is the game's: the module adds no water and harms nothing, unless counted.
- Counted water (decision 0802): resource `WeatherWater` {`field` (0: lowest), `kind` ("":
  water)} beside `Weather` and a fluid field under it. Cells then hold vapour and cloud in
  cm3; the field's open water evaporates, rain falls into it, nothing is made or lost, and
  humidity, cloud and rain come from the stores (paints of them are overwritten). Recipe keys
  `air_depth_m`, `evaporate_mm_day`, `evaporate_wind`, `cloud_full_mm`. `weather_read` gives
  `water` m3. Error: `weather.water`.
- Errors: `weather.settings`, `weather.recipe` (unknown keys refused), `weather.state`,
  `weather.watch`.
- Weather driving the wind: add a `Wind` resource (decision 0479). After each pass its direction
  and strength follow the cell under the first camera; your `gustiness` stays. Without `Wind`, none is added.
