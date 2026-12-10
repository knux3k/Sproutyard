# 0372: Wind on water as built: a lean on the top layer's faces

Date: 2026-12-10. Status: accepted. Package PHY-14 (design: decision 0719; core: 0477;
wind: PHY-7; weather: 0423, 0424; gases: 0484).

## Context

A storm should push a lake: water piles up on the downwind shore and an oil slick drifts.
Wind already moved bodies (PHY-7) and gases (PHY-12), not liquids. The push must keep
volume exact, stay integer and deterministic, change nothing in still air, and match the
textbook wind setup of a closed basin within 20%.

## Decision

- **Physics.** Wind stress on water is `rho_air C_d |U| U` (air 1.225 kg/m3, drag
  1.3e-3, a textbook constant). In a steady state it balances the surface slope
  `rho_w g h dEta/dx`, so the lake tilts by `rho_air C_d U^2 L / (rho_w g h)`.
- **Integer push.** Per coarse cell the step gets `Grid::wind`, the stress over water's
  density and g times the cell side, in square micrometres along X and Z
  (`grid::water_push`, capped under 2^36). In `outflow` the top layer of a cell (the
  lightest type present) adds `push / depth` (depth not under 1 cm) to its head toward the
  downwind face and takes it from the upwind one, capped at a quarter of the depth. A
  uniform wind on a uniform depth then holds exactly the textbook slope. Lower layers take
  none (oil on water shields it).
- **Per type.** `Consts::wind_k` scales the push by `1 - viscosity` and by water's density
  over the type's own (a light oil leans further), under 2^26 so the product fits i64.
- **Where the wind comes from.** The same reading as the gases: the weather's per-cell
  wind where it covers the point, else the global `Wind` with its gusts, read once per 8 m
  block. The world is looked up once per field step (`WindSrc`).
- **Not state.** The push is recomputed at every coarse step and the tiles read this
  tick's wind over their coarse cells every tick, so nothing is saved and a reloaded scene
  continues with the same bytes. In still air (no weather, no `Wind`, or strength 0)
  `Grid::wind` is empty and the step is the old one, so every pinned hash stays.
- **Waking.** Wind on still water keeps its chunks stepping (`Grid::stir_wet`, awake only:
  a step that moves anything marks the chunk changed itself). A windy lake therefore costs
  what a moving lake costs.
- **Fine tiles.** Each tile cell takes the push of its coarse cell's wind at its own cell
  side (`Fine::set_wind`), and a tile with wind on its water keeps stepping.

## Measured (cloud Linux, 4 cores)

`cargo test -p engine-fluid --test wind`:
- A closed basin 64 m long, 0.5 m deep, in 20 m/s: 7.25 mm rise over 62 m against the
  textbook's 7.65 mm (5% under), steady after 100 s; with 0.5 m fine tiles over the
  downwind end, 6.96 mm against 7.40 mm. Volume exact.
- Oil over water in a gusty 25 m/s gale gathers downwind; both volumes exact.
- No `Wind` and a `Wind` of strength 0 give the same field bytes.
- The same hash on 1 and 4 threads (gusty), and the same scene text after save, load and
  continue (steady wind: a scene reloaded from text restarts its clock, and gusts follow
  the clock).

Cost (`--release -- --ignored`), a 256 x 256 lake 1 m deep: 5.8 to 7.2 ms a step in wind
(that of a moving field), of which the wind reading and push are about 0.4 ms; still water
sleeps at 0.01 ms. At `every` 4, about 1.5 to 1.8 ms a tick.

Example and stability mode `fluid-wind`: a gusty 18 m/s wind over a lake with an oil slick
and fine tiles at the downwind jetty.

## Not done

No ripple strength for the surface shader and no spray (both drawing only, left for a
later package). The surface drift is that of the depth-averaged flow; there is no separate
surface current or Coriolis turning. Waves are not resolved beyond what the height field
carries.
