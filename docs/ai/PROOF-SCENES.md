# Proof scenes (plan line 9, W8)

Six small original games that prove the engine end to end, built the way an agent builds a
game: scenes through operations (a recipe in `build.ops.json`), gameplay in TypeScript, tests
that play the game with scripted input. Decision 0050. Proof test:
`crates/engine-cli/tests/proof_scenes.rs`.

## Games

| Game | Genre | Directory | Status |
| --- | --- | --- | --- |
| Lantern Keeper | top-down 2D | `games/lantern-keeper/` | done: wins with scripted input; idle run loses all lives |
| Ember Run | 2D side-scroller | `games/ember-run/` | done: wins with scripted input (14 of 15 embers, two hits); running into the first gap loses all lives |
| Cloudstep | 3D platformer | `games/cloudstep/` | done: reaches the beacon in about 11 s with scripted input, no falls; walking straight ahead falls again and again |
| Crystal Ward | top-down 3D | `games/crystal-ward/` | done: survives five waves with scripted input (crystal at 5 of 10); idle loses in wave 3 |
| Dust Circuit | racing | `games/dust-circuit/` | done: three laps against an AI rival; the scripted drive (analog steering) wins in about 24.6 s with no wall contact; idle loses to the rival |
| Signal Yard | first-person shooter | `games/signal-yard/` | done: an agent played it through the MCP server (closed loop, aim speed capped) and its recording clears three drone waves in about 24.6 s, taking 3 hits; idle loses to wave 1 |
| Gearbug Garden | 3D maze (game starter) | `games/gearbug-garden/` | done: made by `sproutyard make` from a brief (decision 0150); the autopilot wins; idle does not |
| Comet Hopper | 2D platformer (game starter) | `games/comet-hopper/` | done: made by `sproutyard make` from a brief (decision 0150); the autopilot wins; idle does not |
| Many Hands | time loop, terrain and water, browser | `games/many-hands/` | done: two trees a day with the earlier days' selves wakes all five on day 3; one day alone wakes two (decision 0980) |
| Paper Boats | water, lava, floating bodies, browser | `games/paper-boats/` | done: six levels, each won by the test player; one who only opens the lake loses the third and fourth (decision 0982) |
| Fluid Lab | particle fluids in a job, job images, browser | `games/fluid-lab/` | done: liquids, bricks, powders and slush that float, melt, burn and react; tests quench lava, set off nitro, crush stone (decision 0987) |

## Recipe for a new proof game

1. `sproutyard op project_init '{"path": "games/<name>"}'`, keep `marionette.json`, remove the
   template scene and test.
2. Write `build.ops.json` (format `marionette.ops`): `scene_create`, `resource_set`
   (`FixedStep`, `InputConfig`, `PhysicsSettings`, `AmbientLight`), `entity_create` per entity,
   last `scene_validate`. Run it: `sproutyard --project games/<name> op batch_run '{"file": "build.ops.json"}'`.
   To change the scene later, change the recipe and rebuild (delete the scene file first), or
   run edit operations and add them to the recipe.
3. Gameplay in `scenes/scripts/*.ts`; keep changing state in `self.state`.
4. Play it: write `tests/play.inputs.json`, check what happened with `observe_events`
   (`"input": "tests/play.inputs.json"`), then write `tests/*.test.json` with event counts,
   `ScriptState.data.*` fields and the `state_hash`.
5. Add the name to `GAMES` in `proof_scenes.rs`, a row above, and a stability mode.

## Generated assets

Each game has generation recipes in `assets/generated/` and a `providers.json` choosing Qwen
for images and Tripo for models (decision 0045, `docs/ai/GENERATION.md`). The paid run happens
on the machine that holds the keys, and every 3D model waits for a person to approve its
reference image. Every recipe is built and every game uses its outputs. Models are drawn with
`ModelPlacement` (offset to the collider's bottom, turned to face -Z, sized to the old box), so
colliders and gameplay are unchanged.

| Game | Recipes | Use once built |
| --- | --- | --- |
| Crystal Ward | `warden`, `crawler`, `crystal`, `pillar`, `ward_wall` (models, each from a `*_ref` image) | In use: warden, spawned crawlers (glow hotter each wave), crystal (glow fades with damage), pillars; each arena wall is an invisible collider shown by five stone wall segments. |
| Dust Circuit | `car`, `rival_car`, `tyre_stack`, `grandstand`, `marker_tower` (models from `*_ref` images) | In use: both cars, marker towers, two grandstands per stand, tyre stacks inside the curves. |
| Signal Yard | `drone`, `crate`, `pylon`, `relay` (models from `*_ref` images) | In use: spawned drones (hits flash through `Emissive`), crates, pylons and the relay mast. |
| Cloudstep | `hero`, `island`, `seed`, `beacon`, `spring` (models from `*_ref` images) | In use: the hero, islands (also the stepping stones and the ferry, scaled down), seeds, the spring and the beacon. |
| Ember Run | `runner`, `ember` (sprites), `rooftops` (background) | In use: runner and embers (`Sprite.image` plus a `SpriteRegion` cropping each to its subject), and a `sky` backdrop the level script drifts with the camera. |
| Lantern Keeper | `keeper`, `lantern`, `ghost` (sprites), `hedge` (tileable texture) | In use: the keeper, lanterns and ghosts (cropped with `SpriteRegion`) and hedge walls. A lit lantern also gets a warm glow sprite on its tile. |

Estimate from `generate_plan`: 26 images at about $0.05 each and 19 models at about $0.40 each
(about $1.30 and $7.60). The owner lifted the Qwen and Tripo caps (the account balance is the
limit), so props are generated too, not only the characters. The swap is a build-recipe change per game (plus scripts that
spawn models), and the pinned state hashes change with it.

## Engine gaps found

Fixed while building (decision 0050 lists why): operations for scene resources; `batch_run`;
`engine.raycast`; characters face their rotation; `CharacterInput`; `engine.emit` without a
detail threw; scenario paths into `ScriptState.data`; event counts in assertions; `input` on
observe operations; sensors report every body type and do not block characters; scripts
teleport bodies through `Transform`; script messages (`engine.send`); the `RoundCuboid`
collider (a sharp `Cuboid` character snags on flat ground and covers about a third of its
distance; Dust Circuit's cars use rounded boxes); mouse look (`axis:MouseX` / `axis:MouseY` from the
window).

Open (not fixed here; each names the cheapest fix seen):

Roadmap packages that close these gaps ([ROADMAP.md](ROADMAP.md)): G1 TWO-1; G2, G3 and G12
SCR-1; the rest of G6 AST-9; G7 and G11 PHY-1; G9 REN-7; G10 and G14 WLD-1; G13 SCR-2; G15
WLD-2; G21 REN-12. A package does not edit this table, because parallel packages would meet
in neighbouring rows: look up the package's status line, and the plan refresh marks the
rows. Marked up to date by DOC-6 (2026-12-12); G5 and G8 are open and no package names them.

| # | Gap | Seen in | Possible fix |
| --- | --- | --- | --- |
| G1 | Fixed by TWO-1 (decision 0440): `TileMap`; a tile game spawned one sprite entity per wall (about 100 in Lantern Keeper). | Lantern Keeper | Done. |
| G2 | Fixed by SCR-1 (decision 0360): another entity's `state` is a read-only parsed copy; it was empty. | Lantern Keeper, Ember Run and Cloudstep HUDs | Done. |
| G3 | Fixed by SCR-1 (decision 0360): `entity.patch(name, partial)`; `entity.set` replaced the whole component. | Lantern Keeper | Done. |
| G4 | Fixed: `ChildOf` places a child from its parent before and after physics, so a camera on a body does not trail (decision 0272). | all 3D games | Done. |
| G5 | `sproutyard screenshot` and `run` (window) take no `--input`; `observe_screenshot` does. | Lantern Keeper | Add `--input` to the CLI command. |
| G6 | Fixed: every game uses its generated images or models; AST-9 measures sprite bounds and grounds and sizes models, so nothing is hand-measured (a model's facing is still given per recipe). | all | Done. |
| G7 | Fixed by PHY-1 (and decision 0737): a character on a moving kinematic platform is carried; it slid off. | Ember Run (the lift is a stepping stone) | Done. |
| G8 | Colors are linear; values picked by eye come out pale on screen (0.2 looks like 0.5). | all | Document it in the component description, or accept sRGB colors in `Sprite`/`Material`/`UiText` behind a flag. |
| G9 | Fixed: shadows (decisions 0063, 0065, 0090) and decals for blob shadows (REN-7); a jump's landing was hard to judge. | Cloudstep | Done. |
| G10 | Fixed by WLD-1 (decision 0425): `primitive:capsule`, `primitive:cylinder` and `primitive:cone`; the hero was a stretched sphere. | Cloudstep | Done. |
| G11 | Fixed with G7 (PHY-1): a character carried sideways kept the drift after leaving the platform. | Cloudstep | Done. |
| G12 | Fixed by SCR-1 (decision 0360): `engine.spawn(.., .., state)`; a spawned entity's first `start` saw `{}`. | Crystal Ward | Done. |
| G13 | Fixed by SCR-2: script files `import` each other; helpers were copied into each script. | Crystal Ward | Done. |
| G14 | Fixed by WLD-1 (decision 0425): a character with a sharp `Cuboid` collider gets the warning `physics.character_cuboid` (it drags on flat ground; `RoundCuboid` does not). | Dust Circuit | Done. |
| G15 | Fixed by WLD-2 (decision 0426): meshes swept along a path; curves were many straight boxes (48 wall segments in Dust Circuit). | Dust Circuit | Done. |
| G16 | Fixed with G4: wheels and a cabin can be children of the body (`ChildOf`); Dust Circuit's cars are still one box. | Dust Circuit | Done. |
| G17 | Fixed: games lock and hide the cursor (decision 0174) and live gamepads are read through gilrs (decision 0172); both were missing in the window. | Signal Yard | Done. |
| G18 | Fixed: `PointLight`, `SpotLight` and `Emissive` (decisions 0063 to 0065); tracers and beacons were only bright colors. | Signal Yard | Done. |
| G19 | Fixed: particles with bursts (decisions 0282, 0403) and decals (REN-7); a screen flash is still made by the game's script. | Signal Yard | Done. |
| G20 | Fixed: `texture.remove_background` keys out the flat background and removes the tinted fringe; the 2D sprite recipes use it. | Ember Run, Lantern Keeper | Done. |
| G21 | Fixed by REN-12 (decision 0401): `Tint` keeps a model's textures and entities take textures; a tint replaced the model's whole look. | Signal Yard, Dust Circuit | Done. |
