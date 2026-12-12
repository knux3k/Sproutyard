# A whole world from one seed file: world recipes

Land, sea, relief, climate, layers, store amounts and scatter in one `<name>.world.json`
(decision 0582). Put `WorldRecipe { file, hash: "" }` on the entity that has
`TerrainTiles` (flat or round): every tile without a tile file is made from it, heights and
layer weights. The tiles' `noise` is then unused. The module writes the file's hash into
`hash`; a load that finds another file logs the event world_recipe_changed.

Check before you load: `world_recipe_check` (`path`) names each stage that cannot be met;
`world_recipe_preview` (`path`, `pictures`: land, relief, climate, layers) gives land share,
heights, warmth, climate and layer shares, store and scatter cover, coarse cost (no tile made).

A worked recipe: an island world of 512 m, 8 x 8 tiles of 64 m.

```json
{ "version": 1, "seed": 5, "world": { "size_m": [512, 512] }, "coarse": 128,
  "land": { "share": 0.45, "wavelength_m": 420, "sea_level_m": 30, "high_m": 6, "depth_m": 12 },
  "relief": { "ranges_m": 34, "range_wavelength_m": 220, "detail_m": 0.6,
              "detail_wavelength_m": 18, "passes": 4, "talus_deg": 32 },
  "climate": { "axis": "z", "warm_c": [24, 8], "wind_from": "west", "wet": 850, "rain_out": 12 },
  "climates": [ { "name": "dry", "wet": [0, 380] }, { "name": "mild" } ],
  "layers": [ { "layer": 1, "where": { "height_m": [-100, 0.8] } },
              { "layer": 3, "where": { "slope_deg": [30, 90] } },
              { "layer": 2, "where": { "climates": ["dry"] } } ],
  "stores": [ { "store": "ore", "amount": 400, "wavelength_m": 40, "where": { "layers": [3] } } ],
  "scatter": [ { "rule": "trees", "where": { "climates": ["mild"], "layers": [0] } } ],
  "expect": { "land": [0.35, 0.55] } }
```

- `world`: `size_m` [x, z] must equal the tiles' size; `radius_m` must equal `RoundWorld`.
- `land.share` is met on the coarse grid exactly; `sea_level_m` is the sea's height above
  the ground's zero: put a `Water` plane there. Heights in `where` are above the sea.
- `relief.passes`: slopes steeper than `talus_deg` slide on the coarse grid (0 to 64).
- `climate`: warmth along `x`, `z` or `latitude` (round), minus `lapse_c_per_km` with
  height; air from `wind_from` leaves the sea at `wet` (thousandths) and dries over land and
  on climbs (`rain_out`: bigger is drier; scale it up for small worlds).
- `climates`: first match by `warm_c` and `wet` ranges; `other` for none. Layers: first
  rule whose `where` holds; none is layer 0. `where` takes `height_m`, `slope_deg`,
  `warm_c`, `wet`, `climates`, `layers` (not in layer rules).
- `stores`: a `GroundStores` store of that name starts from the rule, not its `start`.
- `scatter`: a `Scatter` with `ScatterClimate { rule }` places copies only where the rule
  holds; with no recipe that has the rule it places none (`scatter_preview` counts them).
- Weather: `"from_world": true` in the `*.weather.json` starts humidity and warmth from
  the climate.
- Every stage is a pure function of the seed and the place: any tile, any order, any thread
  gives the same bytes. A tile is stored only once edited.
