# 0582: World recipes: one seed file, pure stages, one coarse grid

Date: 2026-12-11. Status: accepted. Package WLD-18 (world recipes), on decisions 0375, 0376,
0423, 0431, 0579 and 0606. Focuses 1 (modularity), 2 (tokens), 3 (performance), 4 (graphics).

## Context

Each world module was seeded apart: `TerrainNoise` shaped heights, a weather recipe set
pressure centres, each `Scatter` had its own mask, each ground store its own start. An agent
that wanted an island world with a dry side wrote four recipes that knew nothing of each
other, and none of them could say how much land, or how much of it was dry.

## Decision

- **One file with a version**, `<name>.world.json`: `seed`, `world` (`size_m` or
  `radius_m`), `coarse`, and short stages with defaults: `land` (share, continent size, sea
  level, lowland height, sea depth), `relief` (ranges, small hills, shaping passes and their
  talus angle), `climate` (warmth along `x`, `z` or `latitude` with a lapse rate; the usual
  wind's side, its wetness off the sea, how fast it dries), `climates` (named ranges of
  warmth and wetness, first match), `layers` (first rule whose `where` holds gives the
  layer), `stores` (start amounts by store name), `scatter` (named rules), and `expect`
  (ranges the preview must stay inside). Unknown keys are refused, so a typo is seen at once.
- **`WorldRecipe { file, hash }`** is a new component beside `TerrainTiles` (no field is
  added to an existing one). With it, a tile without a tile file is made from the recipe
  (heights and layer weights) instead of the tiles' `noise`. The module writes the file's
  FNV-1a hash into `hash`; scene and save carry it; a load that finds another file logs
  `world_recipe_changed` with both hashes and goes on with the new file. A tile is stored only
  once edited (decision 0376): edits stay differences from the recipe's bytes.
- **Every stage is a pure function of the seed and a place** (`+ - * /` and `libm` in
  `f64`): `[x, 0, z]` metres on flat ground, the unit direction on a round world (noise on
  the sphere, so faces meet; a vertex several faces share is computed at one copy, and its
  slope from tangents that depend only on the direction). Flat tiles take slopes from a ring
  of one more vertex, so two tiles give a shared vertex the same bytes.
- **One coarse grid per recipe** for what needs a wide view, `coarse` cells on the long side
  (16 to 1,024; longitude by latitude on a round world): the continent noise threshold that
  gives exactly the asked share of land (by area), the shaping passes (each cell moves a
  tenth of every height difference past the talus to or from each neighbour, reading only the
  last pass, so rows run in parallel and mass is kept; a tile adds the change bilinearly),
  and the wet and dry sides (air leaves the sea at `wet`, loses a share over each cell of
  land and on each climb, takes water up over sea; a round world's rows go round twice). Rivers
  are not a stage: a game that wants them reads the coarse heights later.
- **Cost**: the coarse grid is made once per recipe and kept in a cache of four by file
  hash. At 1,024 by 1,024 with 16 shaping passes: 228 ms on 4 threads, 494 ms on 1 (release,
  cloud container), 12 MB kept (three `f32` arrays), about 60 MB while it is made. A tile of
  65 by 65 vertices costs about 3 ms on one thread in release, inside WLD-9's tile load.
- **Seams, not links**: stores and scatter rules, and weather, reach the recipe without new
  crate dependencies. Ground stores live in the terrain crate and read the recipe directly: a
  store named in the recipe starts from its rule instead of its own `start`. A new core seam,
  `engine_core::climate::ClimateAccess` (`at`, `keep`), lets weather and scatter ask. A
  `Scatter` with the new `ScatterClimate { rule }` places copies only where the rule holds
  (none when no recipe has the rule; `scatter_preview` counts them as `climate`). A weather
  recipe with `"from_world": true` takes its background humidity and warmth per cell from
  the climate; without it nothing changes.
- **Operations**: `world_recipe_preview` answers from the coarse grid alone, under 2 KB
  (shares of land, climates, layers; store and scatter cover; heights; warmth; cost) and
  writes small stage pictures on request; `world_recipe_check` names each stage that
  cannot be met and every `expect` range the preview leaves.

## Focuses

1. Modularity: optional, off by default; a scene without `WorldRecipe` builds, hashes and
   draws as before. Weather and scatter read through a seam; no crate learns another.
2. Tokens: a whole world is about 20 lines of JSON; preview and check answer in under 2 KB.
3. Performance: tiles stay pure functions made on the job pool; the wide-view work is paid
   once per recipe, cached with a bound.
4. Graphics: layers by height, slope and climate give a coast its sand, rock and grass
   without painting.

## Not done

Towns, roads and content; a history of the world; a single `Terrain` from a recipe (only
tiled grounds); layer blending between rules (each vertex takes one layer and the shader
blends between vertices).

## Later

- 2026-12-12: the stability mode `world-recipe-render` waits up to 90 s for its first tick
  (`hang_s`). The 20 s default counts scene load, renderer setup (about 43 pipelines, the
  water's see-through ones among them) and the first frame; on Windows' software GPU that
  start took over 20 s although every later frame was quick, while on Linux it takes about
  3 s.
