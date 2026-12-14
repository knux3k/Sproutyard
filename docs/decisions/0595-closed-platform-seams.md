# 0595: Seams for closed platforms, and the audio output as the proof

Date: 2026-12-14. Status: accepted. Package PLT-5. Focuses 1 (modularity), 2 (tokens).

## Context

Console development kits are under agreements that keep their code out of an open
repository, so the engine plans no console port. A person or agent holding such a kit still
needs to know what a port replaces, and that each part can be replaced without forking an
engine crate.

## Decision

- One page, `docs/ai/CLOSED-PLATFORMS.md`, lists each seam with its file and the trait or
  function that a port supplies, and says where a seam is not yet reachable from outside
  (marked "gap"), so nobody finds out by trying.
- The audio output is the proven seam. `Player<B: Backend>` was already generic over kira's
  `Backend` (the offline mixdown uses it); its only public constructors were the default device
  and the mixdown's. `Player::with_backend(base_dir, backend_settings)` makes any `Backend`
  usable, with no change to the player's behaviour (the default device path is unchanged).
- The proof is `crates/engine-audio/tests/outside_device.rs`: a cargo project under
  `tests/fixtures/outside-device` with its own `[workspace]` (outside the workspace as cargo
  sees it) implements a `Backend`, depends on `engine-audio` by path, and runs the player on
  it. The test copies its manifest and the workspace's `Cargo.lock` to a run folder, so the
  tree gets no stray files, and builds into `target/outside-device`. It runs in the full
  suite, not the quick check (it builds the player's dependencies once).
- Nothing about any console is written: no kit names, no SDK calls, no agreement text.

## Consequences

Gaps found while writing the page stay listed as gaps in it. They are open work for a port's
owner, not planned packages: the window and surface set-up take a `winit` window, and the
gamepad poller wraps `gilrs` directly (a port queues its own `pad:` inputs instead).
