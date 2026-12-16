# Roadmap: shipping a game to players (SHP)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0610 to 0629 (no spare; 0626 to 0628
are lent to PHY-16 and AST-16, decision 0334).

## Area rules

- A shipped game is the `sproutyard` game binary beside `game.package.json`
  (`crates/engine-cli/src/packaged.rs`, decision 0140). Keep that binary lean: what it
  needs at run time lives in the CLI or host crates, not in the packaging crate.
- Player data (saves, settings, bindings, crash folders, caches) goes under the per-user
  folder the packaged game already uses for saves, each kind in its own bounded
  sub-folder. Nothing is written beside the executable.
- Settings and other per-player choices are presentation. They never enter the state hash
  and the simulation never reads them; what changes the game itself (difficulty, rules) is
  game state and belongs in `GameState` (CORE-5).
- Nothing leaves the player's machine. No telemetry is planned. A crash report is a file
  the player may choose to send. Reports hold no user name, no absolute path and no
  machine name.
- Uploading to a store, signing with a certificate and anything with an account or a fee
  are person-only steps (RULES.md rule 3). Build the files and the exact commands, mark the
  step as the owner's, and stop.
- Earlier packaging proofs are in the packaging proof file under `docs/ai/proofs/`; device
  runs are owner sessions ([owner.md](owner.md)).

## SHP-1 Player settings and quality presets

- Status (SHP-1): done 2026-12-02, PR 161, level usable, OWN-4 pending
- Proof (SHP-1): `cargo test -p engine-cli --test settings` (5 pass, Linux, lavapipe): `examples/settings.scene.json`'s buttons set quality low and music 0.5, the file keeps both, a second process reads them; its recording replays to the same hash without a file; a bad value gives its default and one log line; low and high hash the same and match `settings-{low,high}.png` (0.47% of pixels differ); `volume.master` 0.5 halves the `audio_render` RMS; packaged smoke keeps settings. Decisions 0610, 0611.
- Unchecked (SHP-1): a real window opening full screen or at the saved size; volumes heard on a device; window keys apply at the next start (live change waits for UI-6); brightness needs tone mapping until REN-5.
- Tier: Opus. Size: M. Wave: 1.
- Needs: AUD-2 (volume per bus). Unlocks: UI-6 (settings screens), FRM-8, L10N-1, A11Y-3,
  SHP-7, SHP-9. It waits for no menu or binding package: those use it later.
- Decisions: 0610, 0611.
- Touches: a new crate `engine-settings`, the window and render set-up
  (`crates/engine-cli/src/render.rs`), extraction for quality overrides.

**Why.** Every shipped game has an options screen: resolution, full screen, quality,
volumes, controls, language. Today none of it exists, and a game cannot offer what stores
and players expect.

**Build.**
1. A settings file per player and game (`marionette.settings`, version 1) with built-in
   keys (window mode and size, sync mode, frame cap, quality preset, render scale,
   brightness, volume per bus, UI scale, language, accessibility options) and keys a game
   declares in `marionette.json` with type, default and range.
2. Quality presets: a table from preset name to overrides of the opt-in look resources
   (shadow size, render scale, anti-aliasing, ambient occlusion, level of detail, and so
   on), applied during extraction. The world is not changed, so hashes are equal on every
   preset.
3. Changes: the game asks through a request resource or a bound widget; the host applies it
   only for the local player, writes the file safely (the crash-safe writer in the save
   crate is the pattern) and reports the new value as an input event the UI can read.
4. Operations `settings_get` and `settings_set` for tests and agents. Headless runs use
   defaults in memory unless a file is named.

**Done when.** A scripted test changes quality and volume through a settings UI and the
values survive a restart of the packaged smoke game; the same recording gives the same
`state_hash` on lowest and highest preset; an unknown or out-of-range value in the file is
replaced by its default with one log line; reference images for two presets differ while
their hashes match.

## SHP-2 Crash reports that replay

- Status (SHP-2): done 2026-12-02, PR 148, level usable, OWN-4 pending
- Proof (SHP-2): `cargo test -p engine-agent --test crash_replay` (4 pass, cloud Linux): a test game panicking on a chosen input leaves a folder that `crash_replay` brings back to the same panic at tick 237; a folder made on Linux (`tests/fixtures/crash-fuse/`) replays on each CI platform; no name or absolute path in a folder; 5 folders and a 2 MiB log after 1,000 runs. Host `report` tests; render `device_lost` test (lavapipe). Decisions 0612, 0613.
- Unchecked (SHP-2): a panic in a real packaged window (error box text, folder on Windows); a real driver reset; VR play in a headset keeps no folder yet.
- Tier: Opus. Size: M. Wave: 1.
- Needs: none. Unlocks: NET-6, NET-8. `state_diff` (TLS-5) reads its folders.
- Decisions: 0612, 0613.
- Touches: `crates/engine-cli/src/packaged.rs`, `crates/engine-host/src/` (logs and
  folders), a new CLI command and operation.

**Why.** When a shipped game crashes, nothing is kept (the panic hook exists only in the
stability suite). Because the simulation is deterministic, a crash can be made exactly
repeatable from a small file: the last snapshot and the inputs since. That turns "it
crashed for a player" into a test an agent can run.

**Build.**
1. While a packaged game runs, keep a rolling snapshot (every N seconds, written off the
   tick as save capture does) and the inputs since it, bounded in size.
2. On a panic or a fatal error: write a crash folder with engine and game version, content
   hash, platform and GPU names, the last log lines, the snapshot and the inputs; show the
   existing error box with the folder's location; keep only the newest few folders.
3. A rolling log file with a size bound for every packaged run.
4. `sproutyard replay <folder>` and the operation `crash_replay`: load the snapshot, feed
   the inputs headless, and return the tick, the error and the last events.
5. A lost GPU device is not a crash: rebuild the device and continue, or exit with a clear
   message.

**Done when.** A test game that panics on a chosen input produces a folder; `crash_replay`
reproduces the same error at the same tick on another platform in CI; folders and logs
respect their bounds after 1,000 runs; no absolute path or user name appears in a folder
(test); MEMORY-AND-CRASHES.md describes the folder.

## SHP-3 The game's own face: icon, version, splash

- Status (SHP-3): done 2026-12-11, PR 379, level slice, OWN-1 pending
- Proof (SHP-3): `cargo test -p engine-package --test face` (5 pass, Linux): a Windows executable fixture written with icon and version is read back with the PNG, ProductName, versions and file name; bad icon, splash and version are refused; the desktop entry names its icon. `cargo test -p engine-render --test face` (2 pass, lavapipe, SPROUTYARD_REQUIRE_GPU=1): the window icon decodes; the splash drawn into a 64x64 target is centred, keeps its 2:1 shape, black around. Decision 0614.
- Unchecked (SHP-3): the splash and icon in a real window and on a real GPU; a real Windows executable in Explorer; the `.desktop` entry in a launcher.
- Tier: Sonnet. Size: M. Wave: 2. Escalate if embedding needs `unsafe` or a C tool.
- Needs: none.
- Decisions: 0614.
- Touches: `crates/engine-package/src/lib.rs`, the window set-up.

**Build.** From `marionette.json`: an icon for the executable, the window and the task bar;
version and product name in the executable's properties on Windows; a desktop entry and
icon on Linux; a splash image shown until the first frame is ready.

**Done when.** `package_build` output carries the icon and version (checked by reading the
files back in a test); the window icon is set in a windowed test; packages without these
settings are unchanged.

## SHP-4 Store delivery files

- Status (SHP-4): open
- Tier: Sonnet. Size: M. Wave: 2.
- Needs: SHP-3; owner for every upload and signature.
- Decisions: 0615, 0616.
- Touches: the package crate, PACKAGING.md.

**Build.** From a package folder, write the description files and the exact command lines
for the store's upload tool and for a second common storefront's tool; hooks for signing on
Windows and macOS that run a command the owner configures; a pre-flight check list as an
operation (`package_check`): controller support, text size on a handheld screen (through
`ui_layout`), save location, licence notices, crash folder, size.

**Done when.** The files validate against the tools' documented formats in tests;
`package_check` flags planted problems; the skill `sproutyard-package-game` lists the
person-only steps separately.

## SHP-5 CI for game repositories

- Status (SHP-5): done 2026-12-06, PR 211, level slice
- Proof (SHP-5): `crates/engine-cli/tests/project_ci.rs` makes the maze and platformer starters, writes their checks with `project_ci` and runs the written `sproutyard-ci.sh` (validate, tests, fast stability) with the CLI under test; a broken test fails it (Linux cloud container, debug build). Own-binary pin from `Cargo.lock` and refusals tested.
- Unchecked (SHP-5): the workflow on real GitHub runners in a game repository, the script under Windows Git bash, and the tag's package jobs.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none.
- Decisions: 0617.
- Touches: `crates/engine-agent/src/project.rs` or `handoff.rs` (templates), a template file.

**Why.** Games live in their own repositories. Each should check itself on every change
without anyone writing a workflow by hand.

**Build.** Operation `project_ci` writes a workflow for a game repository: build against a
pinned engine revision, run `project_validate`, the game's scenario tests and its fast
stability modes on Linux and Windows, and build packages on a tag. Cached, with the
software GPU set up as the engine's own CI does.

**Done when.** The template passes on both starter templates in the engine's CI (a job that
generates a game, writes the workflow and runs its steps locally); the handoff skill
mentions it.

## SHP-6 Build variants

- Status (SHP-6): done 2026-12-12, PR 409, level usable
- Proof (SHP-6): `cargo test -p engine-package --test package a_demo` (demo variant: own entry, fewer files, constant 3; unknown variant refused), `cargo test -p engine-net --test build_tag` (host and client refuse another variant, watchers too, same or no tag joins), `cargo test -p engine-settings variant` (manifest to `BuildVariant`); drift hash unchanged. Linux container, no GPU. Decision 0618.
- Unchecked (SHP-6): a full `package --variant demo` build of a game (the package CI job builds no variant); a script reading `BuildVariant` in a real window.
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: none.
- Decisions: 0618.
- Touches: the package crate's game settings.

**Build.** Named variants under `package` in `marionette.json` (release, demo, dev): each
with its own entry scene, exclude list and a constant the game can read. The variant name
is part of the content hash that lockstep peers compare.

**Done when.** A demo variant of a proof game ships fewer files and reads its constant;
peers of different variants refuse to connect with a clear message.

## SHP-7 Mods

- Status (SHP-7): done 2026-12-12, PR 411, level slice
- Proof (SHP-7): `cargo test -p engine-agent --test mods` (night-garden adds a level, replaces keeper.png in `examples/modded-lantern`; no mods, lantern-keeper hash; native, wasm import, link, replace refused with codes; script loop stalls no tick; reads outside refused; as `mods_pack`'s pack: same content id and hash, damaged pack `mods.pack`); `-p engine-host --test mods_confined`; `-p engine-net --test content`; `-p engine-cli --test netplay_e2e a_client_with`, `--test frozen_formats` (v1 mod pack). Linux. PR 482. Decisions 0619, 0620, 0629.
- Unchecked (SHP-7): no in-game mods menu; prebuilt `.wasm` only import-checked, never run; Windows links and paths; packaged play with mods (folder or pack) not in a test.
- Tier: Opus. Size: L. Wave: 3.
- Needs: AST-15 (file layer), SHP-1, SCR-2. Mods as pack files waited for AST-12 (built
  after it, decision 0629).
- Decisions: 0619, 0620, 0629.
- Touches: the file layer, packaged start-up, session handshake.

**Why.** Scripts are already sandboxed (no files, no clock, bounded run time), so player
mods can be safe by construction, which few engines can say.

**Build.** A mod is a folder or pack with a manifest, layered over the game's files in a
set order: new scenes, prefabs, scripts, art, and replacements where the game allows.
Enabled per player in settings; the active set is part of the content hash for sessions.
Checks, load order rules, data patches and the conflict report are SHP-11 (decision 0333):
build the manifest and the layering so that it can add them. Code in a mod (the owner's
answer of 2026-12-06): sandboxed scripts, and sandboxed WebAssembly modules run as jobs
are (no file or network access, bounded time and memory, deterministic); never native
code. A mod that ships a native library is refused with a code.

**Done when.** A sample mod adds a level and replaces a texture in a proof game; a mod
cannot read outside its files or stall a tick (tests); two peers with different mod sets
are refused.

## SHP-8 Credits and notices from the records

- Status (SHP-8): done 2026-12-06, PR 218, level slice
- Proof (SHP-8): `cargo test -p engine-package` (Linux cloud container): all eight games in `games/` credit every asset from its provenance file and write `CREDITS.txt`; a planted `assets/rock.png` with no record makes `package` fail with `package.no_license_record` and its path before any build; unit test covers pool, generated, owned and declared records and a declaration that forbids other engines. `pool_e2e`, `prefab_e2e`: the records now travel with fetched and placed assets. Decision 0621.
- Unchecked (SHP-8): a full package build with `CREDITS.txt` inside (main's Package job builds cloudstep); a real pool library asset with author and page, and a real owned import, in a package.
- Tier: Sonnet. Size: S. Wave: 1.
- Needs: none. The credits screen itself is part of UI-6.
- Decisions: 0621.
- Touches: `crates/engine-package/src/licenses.rs`, `src/credits.rs`; `pool_fetch` and
  `prefab_instantiate` copy the asset's record.

**Build.** `package_build` writes a credits file from what the project already records:
pool assets and their authors, generated assets and their providers, fonts, imported assets'
declarations, the engine and its dependencies. It fails when an asset in the package has no
licence record.

**Done when.** The six proof games produce credits with every asset accounted for; a
planted asset without a record fails the build with its path.

## SHP-9 First-run hardware check

- Status (SHP-9): done 2026-12-12, PR 407, level slice, OWN-1 pending
- Proof (SHP-9): `cargo test -p engine-settings --lib hardware` (supplied timings pick high, medium or low; none holding the target gives low; no drawing gives none; one hitch in 100 frames is ignored; runs once, kept in the file, never without a file); `cargo test -p engine-cli --lib hardware` draws the settings example at every preset and stores a preset (Linux cloud container, software Vulkan, `SPROUTYARD_REQUIRE_GPU=1`). Decision 0622.
- Unchecked (SHP-9): the choice on real hardware (a weak and a strong GPU) and the extra first-start time in a packaged game.
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: SHP-1.
- Decisions: 0622.
- Touches: packaged start-up.

**Build.** On first start, draw a fixed offscreen test for about two seconds, pick the
quality preset that holds the target frame time, store it, and let the player change it.

**Done when.** Supplied timings pick the expected preset in a test; the check is skipped
after the first run and in headless runs.

## SHP-10 Saves for large worlds: written in parts

- Status (SHP-10): done 2026-12-10, PR 303, level usable
- Proof (SHP-10): `cargo test -p engine-save --test parts` (10,000 parts, 10 changed: 10 parts and a manifest; every write-step prefix loads old or new; damaged or missing part loads the backup; no parts, same single file); `-p engine-cells --test save_parts` (kept cells as parts, hash kept, v1 part migrated); frozen `save.v2.msave`. Release, Linux cloud container: capture 0.40 ms main thread, writer 39 ms, manifest 460 KB, load 0.1 to 0.4 s. Decisions 0623, 0624.
- Unchecked (SHP-10): Windows rename and flush; a real power cut; kept cells stay in memory (0624); terrain, fluids and crowds have no part functions yet.
- Tier: Opus. Size: M. Wave: 2.
- Needs: none for the part store; WLD-11 for cell parts.
- Decisions: 0623, 0624.
- Touches: `crates/engine-save/src/store.rs`, `crates/engine-save/src/writer.rs`,
  the save module interface.

**Today.** A save is one file with every module's bytes, replaced as a whole with a
backup (decision 0076), with versions and migrations. That is right for a scene and wrong
for a world of thousands of tiles, of which a few changed.

**Build.** A save may be a folder: a small manifest (the existing header, plus a list of
parts with their hashes) and one part per world cell, terrain tile or module grid. A save
writes only parts whose content hash changed, off the tick, then replaces the manifest in
one rename: a crash leaves the old manifest and the old parts, which are kept until the
new manifest is on disk. Migrations run per part as it loads. A module with large state
(terrain, fluids, crowds, weather) saves through one interface: list parts, write a part,
read a part. Slots, autosave and the script calls work unchanged on both kinds.

**Cost.** The main-thread part of a save stays under the existing 2 ms; writing grows
with what changed, not with the world.

**Done when.** A world of 10,000 parts with ten changed writes ten parts and a manifest;
a kill at every write step (test) leaves a save that loads as old or as new, never mixed;
an old single-file save still loads; a part from an older version migrates on load;
budgets recorded.

## SHP-11 Data packs: checked, ordered, and conflicts named

- Status (SHP-11): done 2026-12-13, PR 424, level slice
- Proof (SHP-11): `cargo test -p engine-agent --test mods` (night-garden, cool-hud, warm-floor in three list orders load as night-garden, cool-hud, warm-floor with one content id; `mods_check` names the HUD colour, winner warm-floor; bad scene refused `mods.bad_file` with its file, game starts; save with warm-floor refused `save.packs` without it; native and wasm refused by `mods_check`); `-p engine-mods --lib`; `-p engine-save --lib`; frozen `patch.v1.json`. Linux cloud container. Decision 0625.
- Unchecked (SHP-11): Windows run of the pinned order; the menus kit's mods page not drawn in a test; packs in a player's data folder not seen by `mods_check`.
- Tier: Opus. Size: M. Wave: 3.
- Needs: SHP-7 (layering and safety).
- Decisions: 0625.
- Touches: the mod loader of SHP-7, `crates/engine-agent/src/project.rs` (validation),
  the menus kit's settings screen.

**Build.**
1. The manifest gains an id, a version, the game versions it fits, packs it needs and
   packs it must load after. Load order is: the game, then packs sorted by those rules
   and by id, the same on every machine; a cycle or a missing pack is refused with a code.
2. Data, not only files: a pack may add rows to a game's data tables or change single
   fields through patch files (add, set, remove at a path), so two packs that touch
   different rows of one table both apply.
3. `mods_check`: every file of every pack validated as the game's own files are (scenes,
   prefabs, tables against the game's schemas, scripts through the script check,
   WebAssembly modules for imports outside the sandbox's list), and a conflict report: which packs set the same field or replace the same file, and which
   one wins. `mods_list`, `mods_order`. The same report on the player's settings screen.
4. A save records the pack set; loading with another set says what is missing before it
   loads.

**Cost.** At load only. Nothing per tick.

**Done when.** Three sample packs with one conflict and one dependency load in the pinned
order on two machines; the report names the field and the winner; a pack with a bad
scene is refused with the file and code and the game still starts; a save made with a
pack refuses to load silently without it; a pack with a native library, or a WebAssembly
module that imports a file or network call, is refused by `mods_check` and at load.

**Later, not planned now.** Self-updating outside a store, analytics, storefront software
kits other than the one optional crate that exists.
