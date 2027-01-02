# How-to recipes

Run `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` and `cargo test` after each.

## Add a component (or resource)

1. Define it with `#[derive(Component, Reflect, Debug, Clone, PartialEq)]` (resources:
   `Resource`; `Clone` is required, saves copy values with it, decision 0073) and a doc comment; the comment becomes the schema description. Core data goes in
   `crates/engine-core/src/` (for example `spatial.rs`); module data goes in that module's
   crate (for example `crates/engine-physics/src/components.rs`).
2. Register it: core types in `register_builtins` (`crates/engine-core/src/builtin.rs`),
   module types in the module's `Module::register`.
3. All fields are required in scene files; keep field names short and units in the doc comment.
4. A reference to another entity uses `SceneRef` so the validator reports dangling ids.
5. Run `cargo run -q -p engine-cli -- docs` and commit `docs/ai/reference/components.md`.

## Add a simulation system

1. Write it in the owning crate. Follow the determinism list in ARCHITECTURE.md.
2. Add it to its group's set (`crates/engine-core/src/sets.rs`, decision 0889): built-ins in
   `add_builtin_systems` (`crates/engine-core/src/builtin.rs`), module systems in
   `Module::add_systems` with `.in_set(LogicSet::...)` (or `InputSet`, `EffectsSet`, ...). A
   new group is a new variant in the stage's chain, at the place it must run; an engine system
   left only in a `Stage` counts as a game's and runs after the engine's sets. Order every
   system inside its set, so `crates/engine-cli/tests/schedule_order.rs` keeps the order.
3. If it keeps state outside components, implement `Module::save` and `Module::load`.
   A module with much state can also give `Module::save_later` the work that makes the bytes, for
   the save's thread to do (decision 1006).
4. Add a test that runs a scene twice with the same seed and compares `Sim::state_hash`.

## Add an operation

1. Pick the module in `crates/engine-agent/src/` (`project.rs`, `edit.rs`, `session.rs`,
   `observe.rs`, `scenario.rs`).
2. Write input and output structs deriving `Deserialize`/`Serialize` and `JsonSchema`, with doc
   comments; add `#[serde(deny_unknown_fields)]` on inputs without flattened fields.
3. Write `fn name(agent: &mut Agent, input: In) -> Result<Out, Errors>`; return diagnostics with
   stable codes, never panic on input.
4. Register it in that module's `ops()` with `op("group_verb", "description", mutating, name)`.
   Mutating means it writes files or changes a session.
5. Extend `crates/engine-cli/tests/agent_e2e.rs` (CLI and, if relevant, MCP).
6. Run `cargo run -q -p engine-cli -- docs` and commit `docs/ai/reference/`.

## Add a game's own Rust module or operation (no engine edit)

Template: `examples/rust-module` (decision 0062).

1. Make a crate for the game depending on `engine-core`, `engine-agent` and
   `engine-cli` (`default-features = false`, `features = [...]` for the parts it uses:
   `physics`, `audio`, `anim`, `xr`, `script`, `import`, `pool`, `generate`, `port`, `jobs-ts`,
   `save`, `nav`; decision 0290).
2. Write a `Module` (unique `name`, `register`, `add_systems` in a `Stage`; place a system
   `.before`/`.after` an engine set such as `LogicSet::Terrain`, or leave it unplaced to run
   after the engine's sets of its stage, decision 0889) and operations
   with `engine_agent::op("group_verb", "...", mutating, handler)`. Handlers get
   `&mut Agent`: `session_sim`, `load_sim`, `write_file`, `resolve`, `call`.
3. `Engine::builder().module(M).ops(ops()).build()?`, then in `main.rs`
   `engine_cli::main_with(engine)` plus the `#[global_allocator]` line from
   `crates/engine-cli/src/main.rs`. Tests use `Agent::with_engine` or `Engine::load_file`.
4. Test the crate alone (`cargo test -p <crate>`) so its features are not unified with the
   workspace's.

## Add save games to a game

Decision 0076; code `crates/engine-save`.

1. Add resource `SaveFormat` to the game's scene: `game` (id), `version` (start at 1),
   `autosave_every` (ticks, 0 for requests only), `autosave_slots`, `migrations` (file
   relative to the scene, or `""`). Everything the player keeps must be in registered
   components or resources; anything else is lost on load.
2. Ask for saves at safe moments from scripts: `engine.save()` (autosave slot) or
   `engine.save("checkpoint", "Gate")`; load with `engine.load(slot)` (none: the newest), read
   slots with `engine.saveSlot(slot)` and show them with `{save:<slot>}` text (decision 0370).
3. Changing saved data: raise `version` and add a step `{ "from": <old>, "changes": [...] }`
   to the migrations file (`rename_type`, `remove_type`, `rename_field`, `set_field`,
   `remove_field`), or a Rust step with `SaveModule::with(Migrations::new().rust(old, f))`
   and `Engine::builder().replace(...)`. Test it: keep an old save under `tests/` and run
   `save_check`, then `save_load`.
4. Agents: `save_write`, `save_load`, `save_list`, `save_check`, `save_delete` on a live
   session. `sproutyard run <scene> --saves <dir>` (autosave, requests, F5, F9), `scene_run`
   and `test_run` with `saves`. A game's own binary: `SaveHost::open(dir, &sim, registry,
   false)` and, after each step, feed what `SaveHost::after_step` returns.
## Network a game (co-op lockstep, Steam, achievements)

Decisions 0210 to 0213; skill `sproutyard-multiplayer`.

1. Scripts read per-player actions `p<slot>.<action>` and the `NetPlayers` resource
   (`examples/scripts/coop-player.ts`). Prove the scene with
   `sproutyard op net_simulate '{"scene":"...","players":4,"late_join_at":200}'`:
   `all_equal` must be true.
2. In the game's binary add `engine_net::NetModule` to the engine, pick a transport
   (`Endpoint::new(UdpDatagram::bind(..))`, or `engine_steam::Steam::load(None)` then
   `.transport(2)`), gather players with a `Lobbies` backend, then each fixed step:
   host `poll`, `set_local`, `next_frame`, `apply_frame` + `Sim::step`, hash when
   `should_hash`, `provide_snapshot` when `needs_snapshot`, `flush`; client `poll`,
   `set_local`, run `frames_due` frames, `flush`.
3. Achievements: a `*.achievements.json` (check with `achievements_check`), a `Tracker` over
   `OfflinePlatform` or `Steam::platform()`. Cloud saves: `sync_dir(save_folder, &[".msave"], ..)`
   at start and after saving, or Steam Auto-Cloud.
4. Steam needs the game's own `steam_api` library next to the executable (never in the engine
   repository) and `steam_appid.txt` during development.

## Build a mesh in game code (terrain, generated props)

Decision 0180. In a module (or any code with `&mut World`):

1. Make a `engine_core::mesh::GameMesh` (positions and counter-clockwise indices; normals,
   UVs, vertex colors and up to two reduced index lists optional), or start from
   `GameMesh::grid(cells_x, cells_z, size_x, size_z, height)`.
2. `GameMeshes::set_in(world, "name", mesh)?` (or `set` on the resource); errors are text.
3. Draw it with `Model { asset: "mesh:name" }` on entities, or `BulkDraw { asset: "mesh:name" }`.
4. Change it by calling `set` again with the same name (same sizes: written in place);
   `remove` frees it. Meshes are not saved: rebuild them from your own state on load.

## Show an image made in code

Decision 0184. Store RGBA8 pixels (sRGB, row 0 at the top, `nearest` for pixel art) with
`GameImages::set_in(world, "screen", GameImage { .. })?`, then name it `game:screen` in a
`Sprite`, `UiImage`, world quad or `ShaderMaterial::textures`. Each frame, rewrite the pixels
with `update("screen", |px| ..)`: same size, same GPU texture, nothing allocated.

## Give a model a game shader

Read [SHADERS.md](SHADERS.md) (decision 0181): write `fn surface` / `fn vertex` in WGSL (a
`.wgsl` file next to the scene, or `GameShaders::set_in` from Rust) and add
`ShaderMaterial { shader, params, textures }` to the entity.

## Take a picture from a game camera (decision 0286)

Insert `engine_core::shots::Shots` and call `ask(ShotRequest { .. })` with a pose, field of
view and size (0 by 0: the screen's). An empty `image` reads the picture back: drain `take_done()` on later ticks
(RGBA8 sRGB rows; save it off the main thread). `image: "cam"` draws a live camera screen that a
`UiImage` or `Sprite` shows as `shot:cam`; ask again each time it should change. Never let
`done` change hashed state. Tests: `engine_render::shots::take_now` on an offscreen renderer.

## Add a game mode, example or proof scene

1. Add the scene (and its action map and input file) under `examples/` or the proof folder.
2. Add a mode to `stability/suite.json`: name, description, kind (`sim`, `render` or `agent`),
   scene, `random_input` if it has an action map, `fast_ticks`, `long_ticks`, budgets.
3. Run `cargo run --release -q -p engine-cli -- stability --mode <name>` and
   `--long --seeds 1`; fix every failure (STABILITY.md, "Fixing a failure").
4. `cargo test -p engine-cli --test stability` checks every scene has a mode.

## Add a crate

1. Create `crates/sproutyard-<name>/` with `Cargo.toml` using `version.workspace`,
   `edition.workspace`, `license.workspace`, `rust-version.workspace`.
2. Add it to `members` in the root `Cargo.toml`.
3. If it adds simulation behavior, implement `engine_core::Module` and add it to
   `EngineBuilder::standard` (`crates/engine-agent/src/engine.rs`). If games may leave it
   out, make it a cargo feature of `engine-agent` and `engine-cli` (decision 0062).
4. Add it to the crate map in ARCHITECTURE.md with its forbidden dependencies.
5. Record why in a decision.

## Start a child process or write a temporary file

Rules: `docs/ai/MEMORY-AND-CRASHES.md`.

1. Add `engine-host.workspace = true` to the crate's dependencies.
2. Child process: build a `std::process::Command`, then `engine_host::spawn(cmd)` (never
   `cmd.spawn()`, `output()` or `status()`; wait on the returned `Child` yourself, or use
   `engine_host::output(cmd)` to run it to completion). It dies
   with the engine on Windows and Linux, even on a kill.
3. Temporary files: `let dir = engine_host::temp_dir("what-for")?;` and write under
   `dir.path()`. The folder is removed when `dir` drops, and by the next engine start if the
   process dies first. Never write straight into `std::env::temp_dir()` outside tests.
4. A new cache or log that lives as long as a session or the process needs a bound; add a
   round of the work that fills it to `crates/engine-agent/tests/leaks.rs`.

## Add an example scene with a reference image

1. Write the scene as JSON under `examples/`, then canonicalize:
   `cargo run -q -p engine-cli -- scene fmt examples/<name>.scene.json`.
2. Use only CC0 or self-made assets; list each file in `examples/assets/LICENSE.md`.
3. Add the name to the lists in `crates/engine-render/tests/render.rs`
   (`same_inputs_give_identical_images`, `matches_reference_images`).
4. Create the reference: `SPROUTYARD_UPDATE_REFERENCES=1 cargo test -p engine-render --test render matches_reference`,
   look at `examples/reference/<name>.png`, and check that `git status` shows no other changed
   reference.
5. Add the name to `every_example_is_valid_and_canonical` in `crates/engine-cli/tests/cli.rs`.
6. Record the reference hash in PROOFS.md.

## Add a game script

1. Write `<name>.ts` next to the scene (or in a subfolder): an ES module exporting
   `update(self: Entity): void` and optionally `start`, `onCollisionEnter`, `onCollisionExit`,
   `onTriggerEnter`, `onTriggerExit`. Example: `examples/scripts/bouncer.ts`.
2. Attach it: `component_set` with `Script` `{ "path": "<name>.ts" }` (relative to the scene).
3. Keep state in `self.state` or components, never in module-level variables (they reset on
   reload and restore). Use `engine.rand()`, never `Math.random` (it does not exist).
4. Optional type check: `sproutyard op script_types '{}'` writes `sproutyard.d.ts`, then
   `tsc --noEmit --strict --target es2023 --lib es2023 --module esnext sproutyard.d.ts <name>.ts`.
5. In a live session, `script_reload` swaps in the edited file; load errors come back as
   `script.*` diagnostics with line and column, runtime throws as `script_error` events.
   Changed images, models, sounds, fonts and shaders reload with `assets_reload`.
6. Add a test that runs the scene twice with the same seed and compares the state hash.
## Add a job (hot loop in TypeScript)

1. Write `name.job.ts` with exported functions over `Float32Array`/`Float64Array`/`Int32Array`
   parameters (rules: `docs/ai/JOBS-TS.md`).
2. `sproutyard op jobs_check '{"path":"name.job.ts"}'` until `ok` is true; apply each `fix`.
3. Try it on data: `sproutyard op jobs_run '{"path":"name.job.ts","function":"f","args":[...]}'`.
4. From Rust: `JobProgram::load(path)?.run(&jobs, "f", len, chunk, &mut [Arg::F32(&mut a), ...])`,
   or keep a `JobLibrary` for hot reload.
5. Test it: same output with `Jobs::inline()` and `Jobs::with_threads(n)`.

## Add an AI provider

1. Add `crates/engine-providers/src/<name>.rs` with a unit struct implementing `Provider`:
   a `static ProviderInfo` (name, kinds, `key_env`, `network`, a default model for every kind
   offered, `verified: false` until a live call has checked the format), `estimate_usd` (an
   upper bound; unknown models at the most expensive known price) and `run`.
2. Network plug-ins build `HttpRequest` values (keys only through `secret_header`), send them
   with `net::send` and parse with `net::json` / `net::str_at`; job APIs use `net::poll` with
   `ctx.max_polls` and `ctx.wait`. Never read the environment or the clock inside `run`.
3. Add it to `providers::all()` in `crates/engine-providers/src/lib.rs` (the order is the
   order `provider_list` shows).
4. Test it in `crates/engine-providers/tests/providers.rs` with the `Scripted` transport:
   request shape, success, job failure, bad answers, and that the key never appears in errors
   or debug output. Update the name list in `crates/engine-cli/tests/providers_e2e.rs`.
5. Run `cargo run -q -p engine-cli -- docs`; record the formats and prices in a decision.

## Add a decision record

1. Number (four digits): a roadmap package uses the numbers on its "Decisions" line; other
   work takes the next free number as DECISIONS.md says. File `NNNN-short-title.md` in
   `docs/decisions/`.
2. Sections: title line `# NNNN: Title`, `Date`, `Status`, `Decision`, `Why`, and optional
   `Consequences`, `Rejected`, `Not done yet`.
3. Other work adds one line to DECISIONS.md. A roadmap package does not: its page lists its
   numbers, and the title lines are the index.

## Add a test scenario (game project)

1. In a project created by `project_init`, add `tests/<name>.test.json`: `scene`, `seed`,
   `ticks`, optional `input` (an `*.inputs.json` file), `assertions` (`field`, `count`,
   `state_hash`, `event`), optional `image` reference.
2. Run `sproutyard op test_run '{}' --json`; results are data (`passed`, `failed`, per assertion).
3. Format: the module docs at the top of `crates/engine-agent/src/scenario.rs` and the
   `test_run` entry in `docs/ai/reference/operations.md`.

## Make a scene playable on a headset (decision 0190)

1. One entity with `XrRig` (`height_offset` 0 for standing) and `Transform`: the play space.
   Add `XrLocomotion` for stick movement, snap or smooth turning and teleport.
2. A head entity: `XrTracked { rig, source: Head }`, `Camera` (near 0.05), `AudioListener`.
3. Two hands: `XrTracked` with `LeftGrip` / `RightGrip`, plus `XrHand { grab_action,
   grab_radius, throw_scale }` and a `Model`. Things to pick up get `Grabbable` (a dynamic
   `RigidBody` keeps colliding while held).
4. Bind actions to `xr:<left|right>/<input>` in the action map (inputs in
   `engine_input::XR_INPUTS`); keep keyboard bindings too for desktop testing.
5. Check without a headset: feed poses with `engine_xr::pose::events` (see
   `crates/engine-cli/tests/xr.rs`) or an inputs file (`examples/xr-throw.inputs.json`).
   With one: `sproutyard xr --probe`, then `sproutyard xr <scene> [--record run.inputs.json]`.
Example: `examples/xr.scene.json`, `examples/xr.actions.json`.
