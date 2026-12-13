# 0642: Hostile input: a seeded mutation loop in safe Rust

Date: 2026-12-13. Status: accepted. Focuses 1 (modularity), 3 (performance: bounded time).

## Context

Scenes, saves, recordings, input maps, scripts, models, images and network messages come
from outside: a file a person edited, a download, a peer. Tests built only valid files, so a
reader that panics on a damaged one was never found. TLS-8 asks for a target per reader that
runs 10,000 cases in the gate and more at night.

## Options

1. A coverage-guided fuzzer (cargo-fuzz). Finds deeper bugs, but its harness is `unsafe`
   glue and a new dependency: the owner decides that, not a thread.
2. A property-test crate as a development dependency. Needs a licence check (TLS-13) and
   brings shrinking we do not need: our failing case is already a seed and a case number.
3. A small seeded mutation loop in safe Rust, shared by every crate's tests.

## Decision

Option 3. `tools/hostile/hostile.rs` is included into each crate's `tests/hostile.rs` with
`#[path]`: no new crate, no dependency beyond `serde_json`, which every target already has.
A case is a corpus entry (a real file from `examples/` or a writer's output) with one to four
byte mutations, or, for JSON readers, one to three nodes replaced by the worst values
(`u64::MAX`, a 70 KB string, depth 300, `1e308`), so the reader gets past the parser into its
own checks. The same base seed gives the same cases; a failure prints
`HOSTILE_SEED=<n> HOSTILE_ONLY=<case>`. A case fails on a panic or over the case time limit
(5 s); a run fails over its time budget (60 s) or when the process grows over 512 MiB.

Gate: 10,000 cases per reader. Night: `.github/workflows/hostile-input.yml` runs 300,000 per
reader in release with the run number as seed, and keeps failing inputs as artifacts. A
planted off-by-one decoder in `crates/engine-core/tests/hostile.rs` proves the loop finds one.
A coverage-guided fuzzer stays an owner decision (`roadmap/owner.md`).

Found on the way: the `gltf` crate panics on a primitive naming a missing accessor, a short
binary chunk, an image with no source, a read past a buffer and an image view out of range;
every glTF entry point of `engine-assets` now runs behind `gltf_file::guarded`, which turns a
panic into an error sentence (a `catch_unwind`, safe Rust), and the five files are fixtures in
`crates/engine-assets/tests/hostile-fixtures/`. A lockstep client added a frame count to a
first tick near `u64::MAX` and overflowed; it drops such a message now, with a regression
test.

## Consequences

A new reader of outside bytes adds a target in its crate's `tests/hostile.rs`. Memory is
bounded only by the process growth check, not per allocation (that would need an allocator
hook, which is `unsafe`).
