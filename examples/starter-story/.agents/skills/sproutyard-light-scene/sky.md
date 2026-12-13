# Sky and time of day

A sky behind the scene, a clock that moves the sun, and ambient light that follows both
(REN-8, decisions 0393 and 0394). Two resources, each optional:

| Resource | Fields | Use |
| --- | --- | --- |
| `Sky` | `kind` ("Gradient", "Atmosphere", "Shader"), `zenith`, `horizon`, `ground` colours, `haze` 0 clear to 1 hazy, `sun_size_degrees` (0.53 real, 0 none), `stars` (0 none, 1 normal), `shader`, `intensity` (1) | the background in place of the camera's clear colour |
| `TimeOfDay` | `hours` 0 to 24, `day_length_seconds` (0 stops the clock), `latitude` -90 to 90 | moves the sun: rises east at 6, highest at 12, sets west at 18 |

- "Atmosphere": blue overhead, pale horizon, orange and red at sunrise and sunset, dark
  with stars and a moon at night. `zenith` and `horizon` are not used; `ground` is.
- "Gradient": the three colours, darker while the sun is down: stylised games.
- "Shader": your own WGSL `sky` function (docs/ai/SHADERS.md, "Game skies").
- The sun is the first `DirectionalLight` (lowest id). With `TimeOfDay` the engine turns it
  every tick and sets its colour (white at noon, orange low, a dim blue moon at night);
  keep its `illuminance` as the noon brightness. It changes one tick after `hours` is set.
- Light from the sky: add `Environment { image: "", intensity, background: false }`. It is
  rebuilt from the sky whenever the sun has moved 2 degrees, three small steps a frame, so
  shiny and rough surfaces follow the day without a hitch. Without `Environment` the sky is
  only a background, and `SkyLight` or `AmbientLight` light the scene as before.
- `Fog` and `FogHeight` fog the sky too; set the fog colour near the horizon colour.
- Add `ToneMapping`: the sky near a low sun is far brighter than 1. Start with
  `illuminance` 2 to 3, `Environment` intensity 0.5 to 1, exposure 0.8.
- `TimeOfDay` is game state: scripts read and set it (`engine.resource("TimeOfDay")`),
  saves keep it, replays agree. `Sky` is looks only.

Cost: the sky is one full-screen pass over the pixels nothing covers, a few `exp` each.
Rebuilding the environment costs a fraction of a millisecond per frame while the sun moves.
`observe_stats` reports `sky_steps` (re-filter steps this frame, at most 3).

## Clouds, rain and snow (REN-14)

| Resource | Fields | Use |
| --- | --- | --- |
| `Clouds` | `cover` 0 clear to 1 overcast, `height` of the base (m, 1500), `thickness` (m, 600), `speed` (m/s along `Wind`) | a cloud layer in the `Sky`, lit by the sun or moon, shading the ground under it |
| `Precipitation` | `kind` "Rain" or "Snow", `rate` mm/h of water (1 light, 4 steady, 15 heavy; snow 1 steady) | streaks or flakes round each camera, slanted by `Wind`, none under what casts a shadow |

- `Clouds` needs a `Sky`. With a `Weather` field, cover, drift, rain and snow come from it
  by place; the resources then only turn the looks on.
- Weather all round the player: `Precipitation`. A local shower or a leak: particles.
- Shaders read how wet things look with `weather_wetness()` (docs/ai/SHADERS.md).
- From above (REN-16): an eye over the layer, or a `RoundWorld`, sees it as a shell with its
  shadow on the ground and rain or snow shafts where the field says. Flying through it is
  fog, then the top. `CloudQuality { half_resolution: true }` draws it at half size (about
  half the cost, softer). The air's glow round a planet is not drawn yet.
