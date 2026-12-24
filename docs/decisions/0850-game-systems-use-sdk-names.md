# 0850: A game's systems find time, ids, input, hands and save parts in engine-sdk

Date: 2026-12-24. Status: accepted. On decision 0698 (the supported Rust surface).

## Problem

A game writing its own Rust systems had to name engine crates directly for the commonest
things a system touches: where an entity is (`Transform`), the tick (`SimClock`), the time of
day, a block of fresh scene ids, the recorded input and the pointer ray, its own save parts and
migrations, and hands. Those crates are experimental (`COMPATIBILITY.md`): any release may
change them, and a game that names them must match the engine's revision and features exactly.

## Decision

- `engine-sdk` exports, with no feature: `Transform`, `SimClock`, `TimeOfDay`, `SpawnIds`,
  `take_ids`, `max_scene_id`; `Part`, `PartMigrate`, `PartFns`, `SplitFn`, `JoinFn` (for
  `Registry::add_parts`); `MigrationStep`, `MigrationAction`, `MigrationFile` (core's
  `migrate::{Step, Action, FileKind}`, for `Registry::add_migration`); `ActionState`, the
  `pointer` module (`read`, `camera_frame`, `screen_ray`, `world_to_screen`), `RumbleRequest`,
  and `XrRig`, `XrHand`, `XrTracked` (engine-input and engine-xr are linked in every build).
- With `save`: `Migrations`, `RustStep`, `SaveModule`. With `hands`: `Hand`, `HandState`,
  `HandTarget`, `HandCommand`, `Grabbable`, `HandGestures`, `HandGestureState`. With `anim`:
  `HandPose`, `HandGrip`, `HandPoseState`. The feature turns on the crate as an optional
  dependency of engine-sdk, so there is one copy of it.
- The surface file lists every name whatever the features (`SURFACE` and
  `engine_agent::docs::RUST_SURFACE` are the same list); a gated name is one line in
  `supported!` with its `#[cfg]`. The kind `type` is added for function-pointer aliases.
- Not exported: `DeviceState`. Raw device values are neither hashed nor sent in lockstep, so a
  system that reads them gives each machine a different world; systems read `ActionState`.
  Module internals (hand carry helpers, grids, codecs) stay out: a game uses the components
  and the core seams.

## Proof

`crates/engine-sdk/tests/game_systems.rs` builds systems on these names alone and runs the
feature-free part; `cargo test -p engine-sdk --features hands,anim,save` compiles the rest.
