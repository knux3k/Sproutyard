# Roadmap: a closed water cycle (air, ground and running water)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Started 2026-12-24 (decision 0800), when a game with a large simulated
world asked for water that is never placed: it leaves the sea and the ground for the air,
the wind carries it, it rains out, runs off, soaks in, comes back, and slowly reshapes the
ground. The packages belong to the world (WLD) and physics (PHY) areas and keep their rules;
this page holds them because `world.md`, `world-2.md` and `physics-nav.md` are near their size
limit. Decision numbers: 0801 to 0809 are set aside for these packages and named on each
one's `Decision numbers` line (the roadmap's own range is used up).

## Area rules

- The rules of [world.md](world.md) and [physics-nav.md](physics-nav.md) hold, and those of
  the modules page ([modules.md](modules.md)): optional, off by default, no cost when off,
  deterministic in the fixed step or a slow system (CORE-10), saved with the scene, read by
  game code through an access hook and by agents through bounded operations.
- **Mechanism, not meaning.** The engine moves water and ground and keeps the books. Every
  rate is data a game supplies (recipe files, the per-layer ground numbers, fluid type
  files, ground stores): what warms a world, how hard a material wears, how roots hold a
  bank. No package here names a game, a material or a climate of its own.
- **One ledger.** Water moves between modules only in whole cubic centimetres, through the
  exact calls of the fluid seam (`FluidAccess::add_cm3`, `remove_cm3`, and the bulk calls of
  WLD-23), and a call books only what really moved. Ground moves only in whole height steps
  of the terrain (`step_mm` at one vertex). The joint totals (air, cloud, snow, surface,
  sea, ground water; ground in place plus ground carried) are a read any test can check
  every pass: equal, not close.
- **Closed edges.** A counted world must not leak at its edges. A flat field in a counted
  cycle has walls at its edges (weather and fluid both); a round world (WLD-15, PHY-15) is
  closed by its shape. A scene that asks for counting with an open edge is refused with a
  stable code that names the edge.
- **Warmth is one number per cell.** Every package that depends on warmth reads the
  weather cell's warmth after the recipe, the world recipe's climate (WLD-18), the game's
  shift (WLD-22) and the day have been applied, so a warmer world behaves warmer whatever
  warmed it.
- **Cost by awake cells.** Each package states its cost on a round world of about 1.3 km
  radius (six faces of about 2.04 km: 32 weather cells of 64 m and 255 coarse fluid cells of
  8 m along a face side, about 390,000 fluid cells) and per awake cell, where awake is a
  fluid cell that moved this step. The headset frame is 11.1 ms (90 Hz); 16.7 to 22.2 ms
  (60 to 45 Hz) is accepted only where a world's scale needs it, and a package says which.
- **Today, before these packages** (main at 39cb46b): weather humidity is pulled toward a
  fixed background per cell and rain comes from cloud over the recipe's threshold; the
  module adds no water (decisions 0423, 0424). Fluid volume changes only through sources,
  sinks, edits and open edges, with a ledger per field and type (0477); fluid never writes
  terrain (0719). Ground stores (WLD-16, 0580) hold amounts per ground cell with exact
  moves and a `soak` and `spring` pair with fluids that the game calls; the engine never
  soaks by itself. The world recipe's climate (WLD-18, 0582) already shifts warmth per flat
  weather cell at load. Fluids carry dissolved types with exact shares (PHY-8, 0480).

## Order

WLD-22, then WLD-23, then WLD-24 (the game needs warmth and water in the air first). PHY-19
may start after WLD-23 is on main (both change the fluid crate's seam; one thread at a time
in `crates/engine-fluid`); PHY-20 after PHY-19. WLD-25 after WLD-23.

## WLD-22 Warmth a game holds

- Status (WLD-22): done 2026-12-24, PR 532, level slice
- Proof (WLD-22): `cargo test -p engine-weather --test warmth` (+3 C reaches 3.00 within 0.05 in 8 passes at 0.4 a pass, 1 and 4 threads alike; mid-pass change saved and loaded; flat field; one round face), `-p engine-cli --test weather` (script, operations); stability `weather-warmth` (hash e42cafc1 at 600 ticks); drift unchanged; cloud container.
- Unchecked (WLD-22): long soak (CI nightly); the world recipe's climate on round grids (not in this package).
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: WLD-14, PHY-15 (for a world's own weather).
- Decision numbers: 0801.
- Touches: `crates/engine-weather/src/step.rs` (`local`), `lib.rs`, `globe.rs`, a new
  `engine_core::weather` resource beside `WeatherAccess`, `crates/engine-agent/src/weather.rs`,
  the script host (`engine.weatherWarmth`).

**Why.** A game that warms or cools its world (by any cause it models) now has to repaint
the warmth of every cell each pass with `weather_set`, and the paint is overwritten as the
cell relaxes toward the recipe. The engine should hold the shift.

**Build.**
1. Resource `WeatherWarmth` (flat) and component `WorldWeatherWarmth` (beside a
   `WorldWeather`): a whole-world shift in hundredths of a degree and an optional coarse
   field, one `i16` per weather cell in the same hundredths, saved as text like the grid.
   Not a field on `Weather` (area rule: no new field on an existing resource).
2. Each pass adds the shift and the cell's field value to the warmth the cell relaxes
   toward (after the recipe, WLD-18's climate and the day), on flat and round grids alike.
   The world recipe's climate, which round grids lack today, is not added by this package.
3. Set through operation `weather_warmth` (whole-world value, or the field painted with
   the shapes of `weather_set`; a dry run) and a `WarmthAccess` hook for game code and
   scripts; `weather_read` reports the shift. Changes apply at the end of the pass under way.

**Cost.** One add per cell per pass; nothing without the resource.

**Done when.** Stepping the shift by +3.00 degrees moves the grid's mean warmth by 3.00
within 0.05 degrees in the number of passes the recipe's `warm_rate` gives (at most
`ln(60) / -ln(1 - warm_rate * dt)`; 8 measured at 0.4 a pass, the formula's 9); the same hash on 1 and 4 threads and after a save
and load in the middle of the pass; a field painted on one face of a round world warms only
that face; a scene without the resource keeps every pinned hash; a stability mode.

## WLD-23 Water in the air as a counted store

- Status (WLD-23): done 2026-12-24, PR 533, level slice, round worlds pending, counted sea pending, joint totals pending
- Proof (WLD-23): `cargo test -p engine-weather --test water` (joint total equal every pass; dry basin fills; dry wind shrinks a lake; +3 C rains about a fifth more and harder on two seeds; 1 and 4 threads; load mid-pass); stability `weather-water` (release p99 0.97 ms); end of pass 0.36 ms on 16 x 16 over 64 x 64; drift unchanged; cloud container.
- Unchecked (WLD-23): decade soak (long run); cost on the round world (its part is not built).
- Tier: Opus. Size: L. Wave: 2. Split the round-world half into a new package if it grows.
- Needs: WLD-14, PHY-15, WLD-22 (for the warmer-world proof only), PHY-10.
- Decision numbers: 0802, 0803, 0804.
- Touches: a new file in `crates/engine-weather/src/` (the counted step), `lib.rs`,
  `globe.rs`; a new file in `crates/engine-fluid/src/` (the bulk seam); a new core file
  beside `crates/engine-core/src/weather.rs` (bulk seam and joint totals);
  `crates/engine-agent/src/weather.rs`.

**Why.** Today humidity drifts to a background and rain makes no water, so a world's lakes
and rivers cannot come from its weather, and a warmer world rains no more than a cold one.

**Build.**
1. Opt-in: resource `WeatherWater` beside `Weather`, component `WorldWeatherWater` beside
   `WorldWeather`, naming the fluid field(s) it trades with and the fluid type (water by
   default). In this mode each weather cell holds vapour and cloud water as `u64` cubic
   centimetres (saved as text with the grid); humidity and cloud in the existing cell are
   then derived from them, so clouds, rain drawing (REN-14), reads and watches keep working.
2. Transport that counts: vapour and cloud water move between neighbouring cells by
   integer upwind fluxes per face, from the new grid's wind at the end of the pass, taken
   from one cell and given to the other, so the total is exact. Sub-steps keep each face
   at most a quarter of a store (at most 64). As built the flat grid wraps instead of
   having walls (decision 0802): with walls a steady wind piles all water on one edge.
3. Capacity rises with warmth: a pinned table of saturation per whole degree (−60 to +60,
   about 7 % per degree, from a fixed formula worked out once and stored as integers),
   blended linearly between degrees. Vapour above capacity condenses to cloud water; cloud
   water above the recipe's share rains out at the recipe's rate. Cloud water below
   capacity evaporates back. So a warmer column holds more and rains more when it cools.
4. Evaporation: from the fluid field under each weather cell, a volume per pass from the
   wet area, the deficit (capacity minus vapour), warmth and wind speed, at the recipe's
   rates, never more than the water there. Plus a per-cell rate a game sets for wet ground
   and plants, drawn from a ground store it names (WLD-16) so that it is counted; without a
   store that rate is refused in this mode.
5. Rain gives the same volume to the fluid field under the cell: split over its coarse
   cells in whole cubic centimetres, the remainder in a pinned order. Snow is WLD-24.
6. Bulk seam for both: `FluidBulk` in core, filled by the fluid module: per rectangle (and
   face) the wet cells and volume of a type, an exact take spread over wet cells and an
   exact give spread over all cells, each returning what moved. As built (0802) the
   exchanges run once at the end of the pass, so a load mid-pass continues exactly.
7. Sea: on a world whose sea is fluid, the sea is fluid water and only a read (cells below
   a level a game sets). On a world whose sea is a drawn plane (WLD-5) a counted
   `sea_cm3` in the state: evaporation over sea cells takes from it and a fluid sink
   marked `to_sea` gives to it.
8. Joint totals: `water_cycle_info` (operation and script read) gives air, cloud, snow,
   surface, sea and ground water and the flows between them this pass and since the start,
   from a core registry each module adds its count to.

**Cost.** One more pair of `u64` per weather cell (6,144 cells on the round world: under
0.02 ms a pass for transport) and one visit per wet fluid cell per pass for the exchange
(about 25,000 a tick with period 16 on the round world; target under 0.1 ms a tick on a
4-core machine, measured and stated per awake cell). Nothing without the resource.

**Done when.** A seeded headless decade of weather time on a small round world and on a
walled flat land keeps the joint total equal every pass; rain fills a basin that started
dry and a lake shrinks under dry warm wind; the same world 3 degrees warmer (WLD-22) has a
higher yearly rain total and a heavier single wettest pass, on two seeds; one hash on 1 and
4 threads and after a save and load in the middle of a pass; a scene without the resource
keeps every pinned hash; budget lines; a stability mode; the weather skill page updated.

## WLD-24 High ground, snow and melt

- Status (WLD-24): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-23, WLD-3 (the ground seam), WLD-15 for round ground.
- Decision numbers: 0805.
- Touches: the counted step file of WLD-23, `crates/engine-weather/src/globe.rs`,
  `crates/engine-agent/src/weather.rs`.

**Why.** Rain that ignores mountains gives no wet windward slopes, no dry lee and no snow
line, and the cycle has no slow store that lasts into a dry season.

**Build.**
1. Ground per weather cell: the mean ground height, read through the ground seam at load
   and again for each changed rectangle, on flat lands and per face on round worlds.
2. Lift: capacity is taken at the warmth of the ground's height (the recipe's lapse rate
   per km), so air carried up a slope cools, condenses and rains on the windward side, and
   air coming down warms and dries. No new rule beyond the lapse rate.
3. Snow store: a `u64` per weather cell. Where the cell's warmth is at or below the
   recipe's snow point, rain goes to it instead of the fluid; above it, it melts at the
   recipe's rate per degree into the fluid under the cell. `weather_read` gives snow depth;
   a reference image draws it through REN-14's snow cover where that exists.

**Cost.** A table read per cell per pass; the ground reread only for changed rectangles.

**Done when.** Raising a range across the wind's path moves the yearly rain to its windward
side (more than twice the lee's on two seeds) on a flat land and on a round world; snow
builds above the snow line in a cold season and its melt keeps a stream running after the
rain stops; the joint total stays equal; one hash on 1 and 4 threads; budget lines.

## WLD-25 Ground water

- Status (WLD-25): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: WLD-16, PHY-10, WLD-23 (the joint totals).
- Decision numbers: 0806, 0807.
- Touches: `crates/engine-terrain/src/stores.rs` (a new file beside it for the flow),
  the fluid bulk seam of WLD-23, `crates/engine-agent/src/terrain.rs`.

**Why.** Ground stores can hold water and trade it with fluids when the game calls, but
the water does not move by its level, soak in by itself or come out as springs, so a spring
cannot outlast a dry season.

**Build.**
1. Opt-in: `GroundWater { store, fluid, kind }` beside `GroundStores`, naming the store
   that holds it (cubic centimetres per unit, WLD-16) and the fluid field it trades with.
2. Level: per ground cell, the water table height from the ground height, the store's
   depth and a porosity from the ground layer's numbers (the ground seam's per-layer game
   numbers, interpreted only as the rates named in the component).
3. Flow by level, not by amount: whole units move toward the lower water table at a rate
   from the layer numbers (conductivity), in WLD-16's pinned pair order on a slow system.
4. Soak and seep by themselves: where fluid stands over a cell with room, it soaks in at
   the layer's rate; where the water table reaches the surface, the excess comes out as
   fluid (a spring or a marsh), both through the exact `soak` and `spring` moves.
5. Wells: `terrain_store_edit` take (already exact) and a level read
   (`terrain_store_read` with `level`) at a point.
6. The store is reported in WLD-23's joint totals as ground water.

**Cost.** WLD-16's spreading cost per changed cell plus one exchange per wet cell per slow
pass; target under 0.1 ms a tick on the round world with a sixteenth per tick.

**Done when.** A wet season followed by a dry one keeps a spring running for at least the
dry season's first half; drawing from a well more than soaks in lowers the level and stops
the spring; the total of ground water and surface water is equal every pass; one hash on 1
and 4 threads; budget lines; a stability mode.

## PHY-19 Ground carried by running water

- Status (PHY-19): open
- Tier: Opus. Size: L. Wave: 2. Escalate any change to the fluid step's cost without it.
- Needs: PHY-8, PHY-10, NAV-6, WLD-23 (the fluid seam's new file only).
- Decision numbers: 0808.
- Touches: a new file in `crates/engine-fluid/src/` (the exchange), the types file reader
  (`types.rs`), a new ground seam resource beside `GroundAccess` in
  `crates/engine-core/src/ground.rs`, `crates/engine-terrain/src/lib.rs` and `tiles.rs` (the
  bulk write), `modules.md` (the erosion line).

**Why.** Running water that never moves ground leaves rivers where they were drawn. Built
in a game it would go through rectangle reads and one edit operation per change, which is
slower and cannot share a ledger with the fluid.

**Build.**
1. Opt-in: `FluidBed { field }` beside a `FluidField` over terrain. The fluid type file
   gains optional carrying numbers (how much ground a type can hold per speed, how fast it
   takes up and drops); a ground layer's game numbers name its resistance; a ground store a
   game names (WLD-16) is a per-cell factor that slows take-up (roots, paving, a lined bank).
2. Carried ground is a dissolved amount of the water (PHY-8's exact shares, decision 0480),
   in height steps at one vertex with a fraction kept, so it moves with the flow and is
   never made or lost.
3. Per awake coarse cell: speed from the face flows and depth; where the cell carries less
   than the speed allows it takes ground up at the rates, where more it drops it. Only
   cells that moved this step do any work.
4. Writes to the ground in whole steps, in batches on a slow system with a stated budget,
   through a new bulk seam (`GroundBulk`: add an array of whole steps over a rectangle,
   returning what was applied at the u16 limits); the rest stays carried. That seam is
   WLD-28's write path in [world-2.md](world-2.md), so wear over tiles nobody is near goes
   to their far store. Meshes, colliders,
   navigation (NAV-6), the fluid's own ground (PHY-10) and the seam's changed rectangles
   follow as for any edit.
5. Joint totals: ground in place plus ground carried, per field, in `fluid_read` and
   `water_cycle_info`.
6. The line in `modules.md` that leaves erosion to the game is replaced by these packages.

**Cost.** One more share per wet cell in the step (PHY-8 measured 10 to 20 % for mixing;
target: no more than 15 % of the fluid step over awake cells) and the batched write (target
under 0.2 ms a tick), stated per awake cell. Nothing without the component.

**Done when.** A seeded stream cuts a channel in soft ground and none in rock; a filled lake
released down a slope cuts a gully; ground in place plus ground carried never changes; one
hash on 1 and 4 threads and after a save and load; a scene without the component keeps
every pinned hash; budget lines; a stability mode; a skill page.

## PHY-20 Banks that wear: bends that move

- Status (PHY-20): open
- Tier: Opus. Size: M. Wave: 2.
- Needs: PHY-19, PHY-9 (fine tiles).
- Decision numbers: 0809.
- Touches: the exchange file of PHY-19, `crates/engine-fluid/src/fine.rs`.

**Why.** Take-up and drop on the bed deepen and fill channels but do not move them
sideways. A river moves its bed by wearing the outer bank of a bend and building the inner.

**Build.** At the fine scale (0.5 m tiles around `FluidFocus` entities), a wet cell next to
a higher dry cell wears that cell's bank at a rate from the flow along the face and the
bank's resistance, carrying the ground off; the slow inner side drops it as PHY-19 does.
The coarse grid, which has no banks at its scale, is unchanged.

**Done when.** A river on a flat plain with a focus on it shifts its bed by at least a
channel width over a long headless run, outer banks moving out and inner bars building;
the joint ground total never changes; one hash on 1 and 4 threads; cost per awake fine
cell recorded.
