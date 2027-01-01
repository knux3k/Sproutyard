# Changelog

Notable changes to Sproutyard (called Marionette before 0.8.0), newest first. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and versions follow
[Semantic Versioning](https://semver.org/). Before 1.0, a minor version (0.x) may break scenes,
operations or the Rust API; such changes are listed under **Changed** with what to do.

## [Unreleased]

## [0.9.1] - 2026-12-31

Google Play app bundles, editable ground and flowing water in the web build, material maps and
levels of detail for STEP models, eye gaze in headsets, and faster, steadier water, crowds and
scene loading.

**Online play: every player and the host need this version.** State hashes change in several kinds
of scenes (each is noted below), so games of different versions fall out of step.

### Added

- `package --target google-play` makes the app bundle Google Play takes, checks it against the
  store's technical rules and writes a checklist of what is left; `package.privacy_url` and the
  menus kit's `privacy` show a privacy policy (0991, #643).
- A game with its own `Cargo.toml` plays in the headset too: packaging reads VR from its features
  or an `XrRig` in its scenes, and warns when the binary lacks `xr` (#580).
- Packaged games can keep the Escape key for themselves with `package.keep_escape`, and
  `WindowControl.close` ends a headset session (#595).
- A game can hear that its window is closing, or its headset session is ending, through
  `CloseNotice` and the action `window.close`, and save before it closes (#614).
- Game code can delete a save slot with `engine.deleteSave(slot)` (`delete_request`); a replay
  never deletes (#613).
- Scatter `plant_many` and `occupied` plant and check many copies in one call, and `near` and
  `plant` are much cheaper (0857, #619).
- Packaged games open on a short, skippable "Made with Sproutyard" card in a window or a headset
  (no tick runs under it; `package.title_card: false` turns it off; `run --title-card` and `xr
  --title-card` show it in development) (0940, #607).
- Controller bindings for the HP Reverb G2, HTC Vive Cosmos and Vive Focus 3, Pico 4, and Meta
  Touch Plus and Touch Pro, each used only when the runtime offers its extension. None has been
  tried on a real controller yet (#587).
- Steam Frame inputs `xr:<hand>/bumper`, `xr:right/button_x`, `xr:right/button_y`,
  `xr:left/dpad_left` and `xr:left/dpad_right`; they stay 0 on other controllers (#587).
- A headset run's report says when the game never had input focus, and times the steps of its
  first frame (#587).
- A stability mode can set `timing_runs` (up to 9) to judge each tick's fastest time over several
  runs, so load from other programs no longer fails tick budgets (#639).
- `engine.crowdAddMany` and `engine.crowdSendMany`, and `points` on `crowd_add` and `to_points` on
  `crowd_send`, add or send many crowd rows in one call, each to its own point (0827, #626).
- `engine.crowdPace` sets a crowd row's own pace, 0 to 10 times its kind's speed (0950, #626).
- `NavWater` reads water depth into walking areas, in bands that cost more or close; waves change
  no routes (0951, #629).
- `NavDeck` carries the way over water or a gap on a bridge that can move (0951, #629).
- `FluidAccess::surfaces` gives surface heights at many points in one call (0951, #629).
- `FluidFocusKeep` lets a focus keep its fine tiles only a chosen distance past its radius (0875,
  #647).
- Ground changes are numbered (`GroundLog`, `GroundChanges`), so water and navigation also see
  digs made late in a tick (0897, #647).
- `FluidWindSettle` lets a wide sea take the wind's tilt at once and read its held wind every
  `hold_ticks`, so a gusty sea sleeps between wind changes (0878, #647).
- `FluidRest` pauses a field's step while keeping it drawn and editable; what changed steps once
  it is lifted (0894, #647).
- `FluidAccess::depths` gives the water depth at many points in one call, about four times faster
  than sampling each (0899, #647).
- `FluidSettle` on a field lets nearly still water come to rest in seconds instead of minutes, for
  example round sunk stones in fine tiles (0960, #647).
- Crowd rows can hold a pose, such as lying asleep or sitting, near and far (0953, #650).
- A game shader whose `vertex` function moves nothing can say `// @still` and keep its contact
  shade (0955, #653).
- Scatter `take_many` takes many copies out in one call, redrawing each square once (0857, #593).
- The parts of a body keep their own materials: `anim_bake_parts` packs them into one atlas, with
  up to four ways of drawing (see-through, glowing), and still draws them in a few calls.
  Libraries baked before still load; bake them again to get the atlas (0849, #599).
- Headset games can use eye gaze to show things and make choices, only after the player turns it
  on; the gaze itself is never recorded, saved or sent (0990, #638).
- The web build carries editable ground and flowing fluids, so a page can play games that use
  them; its module grows by about 0.9 MB compressed (0980, #641).
- A fluid type can `glow` (0 to 16). Lava is then drawn molten and opaque, with a dark crust and
  bright cracks that move with the flow, also under a film of water too thin to draw (0985, #641).
- `JobImages` shows a job's arrays as pictures (`game:<name>`) in materials and UI, without Rust
  code (0986, #641).
- Three proof games for a browser, each with a page for any static host: `games/many-hands`,
  `games/paper-boats` and `games/fluid-lab` (0980, 0982, 0987, #641).
- A material map (`.materials.json`) draws a model's parts by material name, through the engine's
  material or a game shader, with one draw per entry for a whole building on one entity (AST-20,
  #659).
- STEP models get texture coordinates along each part's grain, and optional baked wear (open air,
  a tone per part, sources and ground, worn edges) as vertex data for game shaders (AST-21, #659).
- STEP models get levels of detail meshed from their surfaces, with parts too small to see dropped
  where parts merge; `levels: simplify` keeps the simplifier (AST-22, #659).

### Changed

- On the Valve Index the grip (`xr:<hand>/squeeze`) now reads how hard it is pressed, not how far
  the fingers curl. On the HTC Vive and Windows Mixed Reality controllers, `primary` is the
  trackpad press, and the Vive no longer sends `thumbstick_click`. New `xr.left.controller` and
  `xr.right.controller` actions name the controller in each hand (#587).
- Scenes with many game-shader materials spend less time per frame finding them, and no longer
  allocate memory for it (#608).
- The first frame's pipelines are built on several threads, so big scenes start sooner on machines
  with several cores (#608).
- World cells do less work per tick while no anchor moves (#608).
- A scene change or a save load no longer freezes the window or the headset. The new world is
  built on another thread, then uploaded a few milliseconds a frame behind the scene's
  `LoadingCard`, which a headset now shows in the world. Ticks, hashes and recordings stay the
  same (#625).
- A module's init may run on a thread that neither ticks nor draws, so it must leave nothing bound
  to a thread. One world's inits still run one at a time, in order (#625).
- Engine systems run in fixed public sets in each stage (`engine_sdk` exports them), so adding a
  game system no longer reorders the engine's and changes results. A game system with no order
  runs after the engine's sets of its stage (#639).
- Games keep running while their window is minimized or covered; a game that wants to pause there
  sets `WindowBackground { pause }` (0970, #633).
- Crowd rows with targets of their own cost much less on large areas, and restore the same from a
  save made while routes were being rebuilt. State hashes of scenes that use own targets change
  (0826, #626).
- A moved cost box repaints only the cells it changed: 0.12 ms where 1,000 boxes took 215 ms
  (0828, #626).
- A mesh that is stored anew all the time, such as moving water, no longer pays for simplified
  copies and an occlusion shape it never uses; `GameMesh::fixed_detail` (0964, #646).
- A fluid step copies only the awake chunks of each strip, so a wide field with a few pools awake
  steps about 2.5 times faster, with the same bytes (0879, #647).
- A coarse field over many tiles not loaded reads their ground tile by tile on the job pool, from
  the heights alone, about 2.5 times faster with the same bytes (0898, #647).
- Each ground tile file is opened once when a world loads, without a lookup first (0961, #647).
- A fluid step costs less again where nothing counts the water in the air, and its instructions
  are counted so a loss shows (0963, #647).
- Drawn water on a flat field shares its rims between chunks and fine tiles, so no gaps or dark
  squares show where they meet; drawing only (0966, #649).
- Crowds on round worlds find their cells faster: a step takes 9 percent fewer instructions, with
  the same results (0954, #652).
- Far views cost much less while the camera moves: the walk that reads stand-ins ahead no longer
  runs every tick (0448, #593).
- Bodies made of many parts draw with far less work: at 400 parts a body, 1,000 bodies take 5 ms
  of render CPU instead of 17 (0848, #597, merged in #599).
- Rust code that builds `BodyForces` with every field named must add the new field `steady`, or
  end with `..Default::default()` (0895, #647).

### Fixed

- On Android, Back works as Escape, `package.keep_escape` counts, a closed game starts again, and
  licence texts are inside the app (0992, #643).
- Made games with menus pause on Escape when packaged, instead of closing (0992, #643).
- Water, paths and plants at the rim of a ground edit read the new ground, and a restored snapshot
  no longer differs from the run it came from there. State hashes of runs that edit ground beside
  water or paths change (0983, #636).
- After a scene change, ground and other code-built meshes and images no longer show the last
  scene's until they are edited (0984, #636).
- Loading in steps now waits for the graphics card between steps, so a big load on a slow card no
  longer ends in one very long frame (#640).
- In a headset, a rig with a `ViewScale` no longer cuts away hands and nearby ground. Games that
  shrank their camera's near plane to work around this must remove that workaround (#639).
- The sea no longer throws a wave when ground unloads under open fine water (0962, #642).
- Crowd rows go round dear ground and take roads (`NavCost`, ground layer costs); before, they cut
  straight through. State hashes of games with both change (0829, #626).
- A save made after an obstacle, cost box, link or the ground changed since the last step now
  loads to the same routes as the game that ran on (0952, #629).
- A lake on a slope with fine tiles falls asleep instead of trickling over the fine edge for ever;
  state hashes change in scenes with fine tiles (0896, #647).
- Bodies resting under water fall asleep instead of creeping for ever, so the water rests too;
  state hashes change in scenes with sunk dynamic bodies (0895, #647).
- A body that a slow stream drags along its bed no longer falls asleep on its way and stops; state
  hashes change in scenes where water moves a body slower than the sleep speed (0967, #651).
- Under `FluidSettle`, a film of water left on a slope no longer keeps its fine tile stepping for
  ever; state hashes of fields with `FluidSettle` and fine tiles change (0965, #649).
- Every package's `THIRD-PARTY.txt` also carries the notices of C code inside crates, of crates
  published without a license text, and of the Rust standard library (0981, #641).

Internal: #634, #637, #644, #655, #600.

## [0.9.0] - 2026-12-24

Round worlds now match flat lands (crowds, water, clouds, far views and streamed tiles), the
engine builds for the web and Android, and a whole-engine review fixed saves, crashes and
advisories before this tag. `engine-sdk`, the supported Rust surface, is in a tag for the first
time. Feature levels are in `docs/ai/STATUS.md`.

**Online play: every player of an online game needs this version.** The wire format changed
(NET-17, NET-18, NET-20), and an older game gets no answer from a host of this version, and the
other way round. Update every player and the host together.

### Added

- Platforms: a build for the web (PLT-2: WebAssembly and WebGPU, native-identical state hashes,
  a `web` package target), touch as recorded input with tap, drag and pinch (PLT-3), a device
  check and seams for closed platforms (PLT-4, PLT-5). Android phones, tablets and standalone
  headsets (PLT-3): an `android` package target that makes a signed APK, ASTC and ETC2 texture
  blocks, phone quality presets, pausing when the app leaves the screen, and a device check run
  on an emulator in CI.
- Network: join codes, a relay program `sproutyard-relay` and Noise sessions, so a game connects
  without a store (NET-4); achievements, boards and cloud saves over HTTP without a store
  (NET-7); rollback play with cheap checkpoints (NET-2); a field codec that sends any registered
  value as compact bytes against a baseline, for server-authoritative play (NET-11).
- Look: shader snippets with `// @include`, and toon, rim, outline, dissolve, matcap and
  gradient surfaces (REN-17, REN-19); noise and distance-field snippets (REN-18); baked light
  for still scenes, with a probe grid and blended reflection probes (REN-11).
- Content: STEP files from CAD load as models, by stage or part, in metres with surface normals
  (AST-17, planned with AST-18 to AST-23 in #519); packed, prepared game data in `game.pack` (AST-12); more file formats, JPEG, WebP,
  KTX2 and quantised glTF (AST-6); importers checked against real files (AST-2); Unity scenes,
  hierarchies, clips, controllers and sounds (AST-3); retargeting and a shared clip library
  (ANI-5); free recoloring of PNG, glTF and glb with `recolor_asset` (#450).
- Games and kits: a racing starter (TPL-6), a story starter with four endings (TPL-8), a
  tile-map village (TPL-10), grid maps in 3D (WLD-7).
- Animation and physics: ragdolls, cone joints and springy bones (ANI-6, a new `Joint` kind);
  tuning and seeing physics (PHY-6).
- Text and sound: string tables and translation (L10N-1), shaped text, right-to-left mirroring
  and local formats (L10N-2), captions (A11Y-1), checks and filters for accessibility (A11Y-2),
  more audio formats and a loudness check (AUD-6).
- Tools: a development console (TLS-6), many agents working in one project with a scene merge
  driver (AI-4), a documented Rust surface for game modules, the `engine-sdk` crate (DOC-3).
- Play: models inside a running game with recorded answers and budgets (AI-7); round worlds
  get far views (WLD-13); translated kit lines and the pending UI-5 parts (KIT-12, UI-5).
- Large worlds: cell files are read ahead in the background while frames are drawn (WLD-11,
  decision 0373).
- Network design: server-authoritative play, design first (NET-3).
- Fixed: glTF attribute accessors with the wrong dimensions are refused (#477); a first-person
  rooms game no longer logs a script error when a key is used twice in one tick, and the
  placed-assets reference is compared softened (#492); cloud sync keeps the local saves, and
  every save, setting and rebind request is answered (#510); packaged VR games keep the player's
  files and paid calls keep to their cap (#511); broken images, sounds, scripts and scenes no
  longer end or hang a running game (#513); a packed game finds its world cells, translations,
  fluid types and mods as a loose one does (#514); achievements, cloud files and scores are
  written to disk on a thread of their own, so a slow disk no longer holds a frame up (#515).
- Security: wasmtime 48.0.12, which runs jobs and other WebAssembly, for three advisories
  (RUSTSEC-2026-0691, 0692 and 0693) (#516); rquickjs 0.15 with QuickJS 0.18, which runs game
  scripts, for use-after-free faults (RUSTSEC-2026-0709) (#518).
- Changed: an operation refuses input fields it does not have; `world_cells_bake` and
  `terrain_tiles_create` replace existing files only with `replace: true`; `crowd_remove` needs
  `rows`, a filter or `all: true`; `project_validate` is paged (#520).
- Fixed: an Android game no longer hangs when the system language, text size or the like changes
  while it runs (#520).
- Fixed: drawing a STEP model no longer panics the renderer (AST-17, #527).
- Content and pipelines: Tripo can rig a generated model, so `model.rig` works with a real
  provider (AST-9, #484); a fuller CC0 pool with a `pool_coverage` count and live sources
  (AST-13, #487); a mod can ship as one `.pack` file beside the folder form (SHP-7, #482);
  fire, rain, snow and heal effect prefabs in the `effects` kit (REN-13, #483).
- Input: pad rumble from hands, and pad button pictures in text (INP-6, INP-1, KIT-16, #476).
- Round worlds that match flat lands: crowds and paths follow the ground of a planet (NAV-7,
  #496); fine water and its flow on round worlds (PHY-18, #497); tiles that are not loaded are
  answered coarse, the same loaded or not (WLD-19, #498); water is drawn on round surfaces
  (WLD-20, #499); clouds follow each world's own weather (REN-20, #500); far views follow a
  camera away from the stream anchor (WLD-21, #501); crowd copies stand on their up and image
  cards are seen from above (ANI-11, #504); streamed tiles are no change to the ground's
  readers (TLS-17, #506); the scene folder and the file layer are in `engine-sdk` (DOC-8, #494).
- Sound: files marked `"streaming": true` are decoded while they play on the device player
  (AST-7, #490).
- Speed: script turns, navigation steps, tile map loading, bulk draw copies and rollback
  restores are cheaper (#508); physics, terrain and scatter keep their per-tick queries between
  ticks, so a tick of any scene with physics is cheaper (#517); a native build compiles the script prelude once per process
  and loads it as bytecode (one reviewed `unsafe` call, decision 0767).
- Releases: `scripts/release-check.sh` checks that the changelog covers every merged pull
  request, prints the surface difference, and builds and packages the release binary's
  starters (DOC-5, decision 0700).

- Added: a stand-in headset for SteamVR, so a VR game can be tested on a PC with no one wearing
  a headset. `sproutyard standin <script>` plays head and controller moves and buttons from an
  input file into a small SteamVR driver (`tools/steamvr-standin/`) that reads as a worn
  headset at 90 Hz with two Index-style controllers. It stays off unless the player runs
  (#568, #573).
- Added: crowd copies can each have their own body shape (longer legs, a thicker neck, a
  bigger head) from shape channels in the crowd bake, in the same draws as identical copies:
  `anim_bake_crowd` `channels`, `body_set`, `engine.bodySet` and `engine.crowdBody` (#555).
- Fixed: memory and save files no longer grow for as long as a game runs. A player's window
  records its input only with `--record`, a web page only after `Game.record()` (#522).
- Changed: every player of an online game needs this version; an older one gets no answer.
- Fixed: one bad client no longer stops an online game; a player who left can come back; large
  Steam messages arrive whole; changes made without a network go up later (#547).
- Fixed: crowds reach goals while obstacles move; `OnStart` sounds start in later scenes and on
  spawned entities; a restored run stays the same with bodies floating in a fluid; cells and
  prefabs take components from `components.json`; the start-up sweep deletes only folders the
  engine made (#558).
- Fixed: a damaged Unity, PSD or glTF file is refused instead of hanging the importer; `scale`
  and `up_axis` move the parts of a model with it; importing again picks up added textures
  (#566).
- Added: a game's own Rust systems can read and use the ground, bodies and the camera, water,
  sky and weather, scattered plants and sounds through `engine-sdk` (#537, #538, #539, #540,
  #542, #543, #544).
- Fixed: far views no longer rebuild cells that were only visited, shade and hide their edges
  correctly, and cost less while the camera is still (#557).
- Content: a STEP file is read once into a cached model that packages carry, so packaged games
  need no STEP reader (AST-18).
- Faster: a tick of a game with nothing to animate, hold or schedule allocates almost nothing
  (the proof games tick 13 to 30% faster), and the final state hashes of a run on a big scene
  take about a third less time. Results are unchanged (#564).
- Fixed: about 60 faults found in the engine review, each with a test. Among them: a browser
  save whose write fails is tried again; packages leave out the project's private notes;
  damaged settings files are kept as `.damaged` instead of overwritten; `game_make` refresh
  keeps the old scenes if a step fails; NaN sounds, empty looping streams, huge script radii
  and broken tile maps no longer hang or corrupt a game; checks that passed without looking
  (empty scenario tests, perf rises from zero, script errors the event log dropped) now fail;
  16-bit glTF textures keep their colours (#564).
- Changed: packages no longer ship `brief.json`, `AGENTS.md`, `CLAUDE.md`, `docs/` or
  `*.provenance.json` (notes for the people and agents making the game, not for playing it). The
  spawners kit's test now expects one `spawner.done` per spawner (#564).
- Added: a dedicated server holds no player slot, so eight players fit beside it; a ninth is
  told the session is full (NET-17, #560).
- Added: online games can stream values that change every tick, such as tracked hand poses
  and grips, with stated rounding; frames are repeated and only a reported gap is sent again,
  so a bad network costs less (NET-18, #569). Every player needs this version.
- Added: joining a big running world no longer stalls the others: the world is copied on the
  tick, packed off it and sent at the link's pace, with progress for the joiner (NET-20, #572).
- Added: a dedicated server keeps its world in saves, every few minutes and when stopped, and
  starts again from them with nobody in it; the same save opens in single player (NET-19, #578).
- Fixed: crowd copies with body shapes no longer fail to draw on Windows (Direct3D): the body
  shaping shader compiles with FXC (#601).
- Added: crowds of individuals: rows with places of their own (NAV-8, #541), who stands near whom
  (NAV-9, #548), crowd copies that look like individuals (ANI-12, #553), and stepping for any
  stance (ANI-15, #536); #571 closes the three packages.
- Added: warmth a game holds (WLD-22, #532).
- Changed: calm water sleeps in a steady wind, and a field can turn the wind off its water (#559);
  a fluid field can step in bands, one each tick (#552); loaded fine fluid tiles keep the coarse
  flows saved under them (#550); the fluid body pass skips when there is no water (#549); few fine
  fluid tiles step on the calling thread (#546); deep water is pulled as if no deeper than half a
  cell a step (#567).
- Added: counted air water (`WeatherWater`, `WorldWeatherWater`): evaporation, clouds and rain
  trade exact volumes with fluid fields, on flat and round worlds, with an optional even `calm`
  deposit (WLD-23, decisions 0802 to 0804, #554).
- Added: bodies built from a library of parts welded to a body surface, drawn in one draw per
  level whatever the parts: groups of places, limbs cut at any joint, worn layers that fit every
  body, smaller parts left out at mid distance (`anim_bake_parts`, `CrowdParts`, `body_set`
  `parts`, `engine.bodyParts`; lint `crowd.parts_unusable`) (ANI-14, #556).
- Content: a STEP model's stages and parts come off as pieces by name (a roof lifts off its
  house), and their colliders follow each solid (AST-19, #545).
- Fixed: deep water next to ground that has not streamed in yet no longer crashes debug builds of
  the fluid step (#577).
- Changed: fluid fields skip dry chunks next to water that cannot reach them this step, with the
  same results (#561).
- Changed: fluid surfaces are built only round their wet cells, in about a third of the time, and
  a mesh that stops changing is not built a second time; `FluidSurfaceHold { mm }` keeps a
  surface's drawn mesh until its water moves more than `mm` (0866, #579).
- Changed: the moving sea's bands balance their work over the pool's threads; a coarse fluid field
  over streamed ground can read its ground finely (`detail` above 1), the same on every machine
  whatever is loaded. `GroundAccess` gained a `coarse_heights` field: Rust code that builds one
  itself sets it to its `heights` function (0869, #581).
- Fixed: scripts report async errors, physics refuses NaN and infinite inputs, decoded sounds have
  a size limit, sound buses no longer pile up across scenes, replays press the same button after a
  language change, and a restored save finds files next to its scene (save format 3; older saves
  load as before) (#582).
- Added: blended game shaders can read the opaque scene's depth with `// @scene_depth` and
  `scene_gap(p)` (0870); in one-pass stereo the copy is one two-layer array, so such shaders and
  soft particles stay one pass for both eyes (0872); `FluidSurfaceEdge` fades a surface where it
  meets the ground and can tint by the depth seen, and ripples no longer repeat visibly (0871)
  (#585).
- Changed: an online game refuses, on its first frame, a world-cell anchor on a camera: it loads
  what one machine sees, so the machines would drift apart. A game on one machine keeps it
  (decision 0890, #590).

Internal: #432, #440, #464, #465, #467, #468, #466, #462, #469, PLT-2, #489, #491, #493, #495, #502, #505, #512, #519, #562, #563, #524, #528, #530, #535, #551, #563, #570, #574, #592, #602.

## [0.8.0] - 2026-12-13

The engine is now called Sproutyard, and most of the work since 0.1.0 adds optional world
modules (fluids, terrain, water, weather, clouds, crowds), more starter games and kits, and a
network layer that can run a dedicated server. The number jumps from 0.1 to 0.8 because the
roadmap is about four fifths done. Feature levels are in `docs/ai/STATUS.md`.

### Changed

- The engine is renamed from Marionette to Sproutyard (decision 0720). The command line tool is
  `sproutyard` (was `marionette`), the MCP server is named `sproutyard`, the environment
  variables start with `SPROUTYARD_` (was `MARIONETTE_`; the old ones are no longer read), the
  project folder is `.sproutyard/` (an existing `.marionette/` spend ledger, and a per-user
  `marionette` settings folder, are still found when the new one does not exist), the skills are
  named `sproutyard-*`, and the crates are renamed to `engine-*`. Ids inside saved files keep
  their spelling (`marionette.scene`, `marionette.json` and the other format tags), so every
  scene, project and save made before still loads and hashes the same.
- `brand.toml` holds the names; `tools/rename-brand.sh` renames in one pass.
- Characters walk on kinematic and child floors as on fixed ones, and no longer sink into floors
  (decisions 0718, 0737). A game that leaned on the old sinking may see a different state hash.
- A character's shape follows its collider (PHY-17).
- Packages always carry the world UI module so a `UiPanel` game passes `package.smoke`.

### Added

- Migration steps (decision 0696): files with old names or an older format version load with one
  warning per file (`migrate.deprecated`, `migrate.old_version`); game modules add steps for
  their own renamed types. `project_upgrade` rewrites a project's files and reports validation
  and tests before and after; `engine_changes` lists the breaks between two versions that the
  project uses (decision 0697). New projects record their engine version in `marionette.json`.

#### World modules

- Round worlds: terrain and cells on six faces, and fluids, weather and crowds across the faces
  (WLD-15, PHY-15); whole worlds from one seed file (WLD-18); ground stores with named amounts
  (WLD-16); scatter as state, with plants and rocks to take, fell and plant (WLD-17); navigation
  that follows the ground as it changes (NAV-6).
- Far views: stand-ins for distant world cells (WLD-13); image cards for far crowds (ANI-10).
- Clouds and weather seen from above (REN-16); structures built in stages that break into
  pieces (PHY-16).
- Fluids as an optional module: a fluid simulation core at two scales, mixing and dissolved
  fluids, fluid over changing ground, fluid fronts that keep their momentum, bodies floating in
  fluid, wind on water and gases carried by the wind, with surfaces you can see (PHY-5 to PHY-14,
  WLD-10).
- Water, and see-through glass and other surfaces that cross each other correctly (WLD-5, REN-9),
  soft particles (REN-13).
- Terrain: a terrain crate, paths and swept meshes, terrain in tiles that stream in and can be
  dug and painted while the game runs (WLD-3, WLD-2, WLD-9); world cells, positions that stay
  exact far from the origin, views at any scale (WLD-11, WLD-12).
- Scatter for many props, grass and wind (WLD-4); a weather field with wind, cloud, rain and
  warmth, and a global wind that blasts and wind zones push on (WLD-14, PHY-7).
- Sky, atmosphere and time of day, fog with height, and a day and night kit (REN-8, REN-10,
  KIT-17).
- Crowds: crowds that pass each other, crowds in the thousands, many characters from baked poses,
  and navigation links, costs and levels (NAV-4, NAV-5, ANI-8, NAV-2).

#### Network

- A dedicated server: `serve` command and a `server-linux-x64` package target (NET-5).
- Host migration and rejoining, desync reports, two processes over real sockets with a bad
  network, long replays, ghosts and spectators (NET-9, NET-8, NET-1, NET-10, NET-6).
- Saves for large worlds, written in parts (SHP-10).

#### Animation, physics and audio

- Hand poses and reacting bodies, inverse kinematics chains, animation graphs, clip events and
  root motion, locomotion kit (ANI-9, ANI-4, ANI-2, ANI-3).
- Compound bodies, height fields and convex parts, vehicles, and world-wide time groups for a
  paused world with live hands (PHY-4, PHY-3, CORE-11).
- Sound effects from recipes, reverb zones and occlusion, sound placed round the head for
  headsets, and only what is heard is played (AUD-5, AUD-4, AUD-9, AUD-8).

#### Rendering

- Ambient occlusion, depth of field, decals, lines and trails, camera views in the window and
  render layers, edge quality (alpha to coverage, FXAA), less CPU time per frame (REN-4, REN-6,
  REN-7, FRM-4, FRM-3, REN-2, FRM-5).
- Clouds, rain and snow (REN-14); frame pacing with automatic resolution (FRM-8); hidden things
  are not drawn (FRM-6).
- Debug views and a labelled screenshot (`observe_frame`), debug shapes (FRM-7, TLS-2).
- A native Steam Frame controller profile and a SteamVR manifest in Windows VR packages.
- Create from prompts in the headset (`xr --create`).

#### Making games

- Card game, grid puzzle, first-person explorer and third-person adventure starters (TPL-9, TPL-4,
  TPL-3, TPL-2); data packs that are checked, ordered, with conflicts named (SHP-11); workers with needs, jobs and hauling
  (KIT-20); music flow (AUD-7); timelines for cutscenes and scripted sequences (ANI-7); 2D scene
  helpers: parallax, tile rules, editor import, tile hits (TWO-4); containers, more widgets and
  themes (UI-8); hand gestures from any device (INP-7); input options (A11Y-3).
- Lights and shadows in 2D (TWO-3); rollback play for fast action games (NET-2).
- Game shaders: the gaps a real game meets (REN-15).
- Shipping: the game's own icon, version and splash (SHP-3), mods (SHP-7), build variants (SHP-6), a first-run hardware check (SHP-9).
- New starter templates: twin-stick arena shooter, physics toy, tower defence, endless
  runner (TPL-1, TPL-11, TPL-5, TPL-7); kits for checkpoints, spawners, scoreboard, weapons,
  enemies, platformer and top-down movement, menus, cameras, arcade cars, grid games, quests and
  mechanisms, first- and third-person characters, dialogue and choices, interact prompts and world
  labels, an effects pack (KIT-3, 5, 14, 11, 10, 7, 8, UI-6, KIT-6, KIT-19, KIT-18, KIT-13, KIT-4,
  KIT-9, KIT-12, KIT-16, KIT-15).
- Gamepads with dead zones, local players and rumble, hands that point, grab and throw with any
  device, action sets, text entry (INP-4, INP-6, INP-5, INP-3).
- Game-defined components and events, scene composition with carried state, curves and tweens,
  imports in job TypeScript, noise helpers, scripts that load a save (SCR-5, CORE-5, CORE-7,
  SCR-6, CORE-8, SCR-7).
- Text tokens, value binding and UI preview, UI motion and HUD helpers, world canvases that match
  the screen, pointer clicks in the world (UI-5, UI-7, UI-9, INP-2).
- 2D sprite animation, glTF files as scenes, loading without freezing, an asset list with import
  settings, fonts, input prompts and icons in the pool, assets placed without hand measuring
  (TWO-2, AST-5, AST-8, AST-7, AST-10, AST-9).
- Package credits made from the license records (SHP-8).

#### Tools

- Looking with numbers (AI-10), an asset bench to measure, view, compare and review a model
  (AST-16), docs that stay small and true (DOC-6).
- Fourteen scene lints with stable codes, `observe_explain` for why an entity does not show,
  move or sound, MCP resources, prompts, progress and cancel (TLS-4, AI-9).
- Automatic playtests, profiles as data, performance history, a weekly mutation run, determinism
  checked on every axis (TLS-7, TLS-3, TLS-11, TLS-10, TLS-12).
- Slow systems run in slices on a budget (CORE-10).
- Hostile input: property tests and fuzzing (TLS-8); the test suite runs in four shares side by
  side in CI (decision 0746).

### Security

- Yanked and vulnerable crates in `Cargo.lock` updated before the release.

## [0.1.0] - 2026-12-06

First public release. Feature levels (slice, usable, proven) are in `docs/ai/STATUS.md`.

### Engine core

- ECS world, canonical JSON scene format with JSON Schema and a validator whose errors carry a
  code, location and suggested fix.
- Deterministic fixed-step simulation: the same seed and inputs give the same state hash on
  Windows and Linux; replays and snapshots.
- More than 100 operations behind one table, run from the CLI (`marionette op`) or as MCP tools
  (`marionette mcp`, with `--tools` groups and `--lean` listings).
- Scenario tests, input replays, a seeded stability suite with time and memory budgets, and a
  shared performance suite.

### Making games

- `marionette make`: interview, brief and a playable, tested maze or platformer (2D or 3D),
  proven winnable by an autopilot.
- TypeScript gameplay scripts with hot reload; parallel TypeScript jobs compiled to WebAssembly;
  game modules in Rust without forking the engine; game WGSL shaders and meshes made in code, skinned meshes bent per copy by joint palettes.
- Physics (Rapier) with joints and character bodies; navigation and gravity on round planets.
- Input with keyboard, mouse and gamepads; windowed play; save slots with autosave and migration.
- Audio files, 3D sound, layered music, a synth and streamed audio.
- Skeletal animation with cross-fades, blend spaces and masked overlays.
- Scene editor (`marionette edit`).
- Headsets through OpenXR (optional), co-op lockstep networking with optional Steam.

### Rendering

- wgpu renderer: PBR glTF models, sprites, screen UI and world-space UI; shadows with cascades,
  sky, HDR environments, reflection probes, bloom, fog, particles; MSAA, mipmaps, BC7 textures,
  culling, level of detail, render scale, foveation, single-pass stereo; optional ray-traced
  reflections.

### Assets and AI

- Asset lookup order: project, owned library, public CC0 pool, online CC0 libraries, generation.
- Image, texture and 3D model generation from recipes (Qwen, Tripo), with caching, provenance,
  a person-set spend cap and person-only approval; an offline mock provider by default.
- Unity and Unreal importers and porting tools (scan, map, scaffold, convert, serde types).
- Skills and handoff files installed into every project for AI agents.

### Shipping

- `marionette package`: a zip per target (Windows x64, Linux x64, Steam Deck, Steam Frame), with
  licenses and a smoke run.
- Prebuilt `marionette` binaries for Windows x64 and Linux x64 (glibc 2.31 or newer).

### Security

- Dependencies checked with `cargo audit` before the release: no open vulnerability (wasmtime
  48.0.11). Keys are kept out of the repository by a secret scan in CI.

### Known limits

- No macOS build and no code signing (Windows SmartScreen warns on first start).
- VR, networking, ray tracing, the Unreal importer and world-space UI are first slices.
- "AI while playing" is not built yet.

[0.8.0]: https://github.com/knux3k/sproutyard/releases/tag/v0.8.0
[0.1.0]: https://github.com/knux3k/marionette/releases/tag/v0.1.0
