# 0698: One facade crate, `engine-sdk`, is the supported Rust surface

Date: 2026-12-13. Status: accepted. Package: DOC-3 (the roadmap reserved 0698 for it).

## Context

A game adds Rust modules and operations (decision 0062). What it could rely on was whatever
happened to be `pub` in `engine-core`, `engine-agent` and `engine-cli`: about 90 modules and
hundreds of undocumented items, none of them promised (COMPATIBILITY.md called the Rust API
experimental). The brief left the choice of what is public to the engine.

## Decision

- **`crates/engine-sdk`** re-exports the supported names, nothing else: errors as data
  (`Diagnostic`, `Errors`, `Severity`, both `codes` modules), the module system (`Module`,
  `Stage`, `Registry`, `Kind`), the simulation (`Sim`, `SimSnapshot`, `Scene`, `EventLog`,
  `EngineEvent`, `SimRng`, `spawn_scene_entity`), the built-in components a game reads or
  writes (`SceneId`, `SceneRef`, `Position`, `Velocity`, `FixedStep`, `Vec2`, `Vec3`, `Quat`),
  operations and the engine (`Agent`, `Engine`, `EngineBuilder`, `Op`, `OpInfo`, `op`,
  `FEATURES`), and the game's `main` (`run`, `Counting`). A game depends on it and on the
  derive crates (`bevy_ecs`, `bevy_reflect`, `serde`, `schemars`), whose macros name them.
- **Cargo features** of decision 0062 move to it under the same names, none on by default.
- **The list is promised.** `docs/ai/reference/surface.txt` has a line `rust engine_sdk::<name>: <kind>`
  for each (written by `sproutyard docs` from `engine_agent::docs::RUST_SURFACE`). The test
  `engine-sdk --test surface` keeps that table, the exports and the committed file equal. A
  rename or removal follows COMPATIBILITY.md like any promised name. Everything else `pub`
  in the crates stays experimental, and the surface file does not list it.
- **Docs are required where the promise is.** `engine-core` and `engine-agent` carry
  `#![deny(missing_docs)]`. A module that is not yet offered has `#[allow(missing_docs)]` on
  its `mod` line (a supported item inside it carries its own `#[deny(missing_docs)]`:
  `module.rs`, `spatial.rs`). Offering a module means documenting it and removing the
  `allow`. The module list of `engine-core` that is offered: `builtin`, `copy`, `error`,
  `module` (part), `registry`, `rng`, `scene`, `sim`, `spatial` (part). `engine-agent`:
  `engine` and the crate root.
- **CI builds the docs** of `engine-sdk`, `engine-core` and `engine-agent` with
  `RUSTDOCFLAGS=-D warnings` (the checks job). Twenty broken intra-doc links in those crates
  were fixed (links to private items became plain code).
- **Doc tests**: the crate page of `engine-sdk` runs three examples (a whole game with a
  component, module, system, scene and ticks; an operation with its error; saving and
  restoring a simulation by hash) and compiles the game's `main`. Together they exercise
  `Module`, `Stage`, `Registry`, `Engine`, `EngineBuilder`, `Sim`, `SimSnapshot`, `Position`,
  `Velocity`, `FixedStep`, `op`, `Op`, `Agent`, `Diagnostic`, `Errors`, `codes`, `run` and
  `Counting`.
- **Done-when**: `examples/rust-module`'s library and binary use `engine-sdk` only; its tests
  keep dev-dependencies below the surface (session plumbing).

## Alternatives

- Document every `pub` item of every crate first: about 870 items in `engine-core` alone, most
  of them render, physics and navigation internals no game should touch. It spends tokens on
  names that would then be promised. Rejected: document and offer module by module.
- Make the other items private: breaks the CLI, tests and other crates that use them, with no
  gain for a game. Left experimental; narrowing follows each module's turn to be offered.
- A prelude module only (no facade crate): a game would still name three engine crates and
  could reach past the prelude by accident. Rejected.

## Consequences

- A game's `Cargo.toml` has one engine dependency; its imports show at a glance what it relies
  on, and `cargo doc -p engine-sdk` is the manual.
- Adding a name is free; the next modules to offer are those a roadmap package needs
  (physics queries, `Module` hooks for navigation and scatter in `module.rs`).
