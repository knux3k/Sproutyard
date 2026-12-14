---
name: sproutyard-add-rust-code
description: Add a game's own Rust module (components, resources, systems, operations) without forking the engine. Use when gameplay needs native speed, porting Burst jobs, or for custom operations, code-built meshes, own WGSL shaders or trimming engine parts.
---

# Add a game's own Rust code

A game extends the engine from its own crate. Nothing in the engine is edited. The engine
repository's `rust-module` example (under its examples folder) is the template: copy it.

Prefer a script for per-entity gameplay and a job file for number loops; reach for Rust when
the data needs structs, 64-bit integers, or the last factor of speed.

## Steps

1. Make a crate that depends on `engine-sdk` (the supported Rust surface, one dependency;
   `cargo doc -p engine-sdk` lists it) plus `bevy_ecs`, `bevy_reflect`, `serde` and
   `schemars`, with only the features the game uses: `physics`, `audio`,
   `anim`, `xr`, `script`, `import`, `pool`, `generate`, `port`, `jobs-ts`, `save`, `nav`.
2. Components and resources: derive `Component` or `Resource`, plus `Reflect`, `Debug`,
   `Clone`, `PartialEq`, with a doc comment (it becomes the schema description). All fields
   are required in scene files. Entity references use the scene reference type so the
   validator catches dangling ids.
3. Write a module: a unique `name`, `register` for the types, `add_systems` placing each
   system in a stage. State kept outside components needs the module's `save` and `load`.
   State built in `init` from components: list those types in `reload_on_edit`, or follow
   live session edits in `edited` (decision 0351).
4. Operations: `engine_agent::op("group_verb", "description", mutating, handler)`. Input
   and output structs derive the serde traits and `JsonSchema`; inputs deny unknown fields.
   Handlers get `&mut Agent` and return diagnostics with stable codes, never panic on input.
5. Build the engine and the binary:
   `Engine::builder().module(M).ops(ops()).build()?`, then in `main.rs`
   `engine_sdk::run(engine)` and the global allocator line from the template.
   The game's binary now has every `sproutyard` command plus its own operations, over the
   command line and MCP alike.
6. Run `skills_install` from the game's binary so agents working on the game get these
   skills, and add a skill of the game's own for each custom operation group.

## Determinism rules for systems

- No wall-clock time, no thread timing, no unordered-map iteration deciding state
  (use ordered maps).
- Random numbers come from the simulation's seeded generator.
- Parallel work goes through the engine's job system, each chunk writing only its own slice.
- Work that need not run every tick (weather, growth, an economy): in `init`,
  `SlowRegistry::add(world, SlowSystem { .. })` with a name, a period in ticks, a unit count
  and a function for a range of units; the engine hands it a slice each tick, saves its place
  and keeps all of them within `SlowSystems.budget_units` (decision 0355).
- `sin`, `cos`, `pow` from the standard library differ between machines: precompute, or use
  the `libm` crate.
- Check: `sproutyard op state_source_check '{"config": "determinism.json"}'` with
  `{"format": "marionette.determinism-source", "dirs": ["src"], "allow": []}` names each
  forbidden use by file and line; a use that cannot change a result gets an `allow` entry
  (`file`, `token`, `reason`).

## Memory and crash rules

- Child processes start through `engine_host::spawn`, temporary files through
  `engine_host::temp_dir`, so nothing is left behind after a crash.
- Every cache or log that lives as long as the process has a bound.

## Checks

- Test the crate alone (`cargo test -p <crate>`) so its features are not unified with others.
- A test runs a scene twice with the same seed and compares state hashes; `perf_sim` with 1
  and several threads gives the same hash.
- Scenarios cover each operation (skill `sproutyard-test-game`).

## Pages

- `meshes-shaders.md`: meshes, images and WGSL shaders built from game code.
