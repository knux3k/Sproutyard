# Closed platforms: what a port replaces (decision 0595)

For a person or agent who holds a console development kit and wants the engine on it. The
engine plans no console port: such kits are under agreements that keep their code out of an
open repository, so a port lives in its own repository and uses the engine as a dependency.
This page names the parts a port replaces. Nothing here names a console or a kit.

Rule of the port (platforms area rules, `roadmap/platforms.md`): the simulation, scene data
and game code never branch on the platform. A port is a new host around `Sim`, which is
deterministic and has no window, device or clock (ARCHITECTURE.md). It is supported when the
drift hash and the proof games' hashes equal the other platforms', as for any platform.

## The seams

State: **proven** (built from outside the workspace by a test), **reachable** (public trait
or function, nothing replaced from outside yet), **gap** (needs an engine change first: do it
in the public engine repository as a generic change, never as a fork).

| Part | Where | What a port supplies | State |
| --- | --- | --- | --- |
| Audio output | `crates/engine-audio/src/player.rs` | A kira `Backend`; `Player::<B>::with_backend(base_dir, settings)` | proven |
| Pads and other input | `crates/engine-input/src/` | Names of the form `pad:South`, `axis:LeftStickX`, `key:KeyW`, turned into events by the bindings and queued with `engine_input::feed(&mut sim.world, &events)` for the next tick (see `Hooks::device` in `crates/engine-cli/src/render.rs`); `crates/engine-gamepad` is one producer (gilrs), not a requirement | reachable |
| Window, surface and frame loop | `crates/engine-render/src/window.rs`: `run_windowed(sim, WindowOptions, &mut dyn WindowHooks)`, `Presenter::new(Arc<winit::window::Window>, ..)` | A host loop that steps `Sim`, extracts a frame and draws; `Presenter` takes a winit window | gap: no hook takes a surface from a platform's own window system |
| GPU set-up | `crates/engine-render/src/gpu.rs`: `Gpu::new(wgpu::Instance, Option<&Surface>)`, `Gpu::headless()` | A `wgpu::Instance` and surface for its graphics API (wgpu has to support the API) | reachable |
| Headsets | `crates/engine-openxr/src/lib.rs`: `run(sim, XrOptions, &mut dyn XrHooks)` | An OpenXR runtime | reachable |
| Files and save folder | `crates/engine-host/src/file.rs` `write_replacing`; `crates/engine-save/src/store.rs` `SaveStore::open(dir)`, or `SaveStore::in_memory` over a `MemoryFolder` the platform copies to its own storage (decision 0755, a web page's); `crates/engine-cli/src/packaged.rs` `data_dir` | A folder the platform allows writes in; crash-safe replace works on any file system with rename | reachable: `data_dir` knows Windows and Linux only (gap) |
| Platform services | `crates/engine-platform/src/lib.rs` traits `Achievements`, `CloudFiles`; `boards.rs` `Leaderboards`, `Presence`; `crates/engine-net/src/lobby.rs` `Lobbies` | One implementation of each; `OfflinePlatform` is the default. `crates/engine-steam` is a worked example | reachable |
| Network | `crates/engine-net/src/transport.rs` `Transport`, `Datagram` | A datagram backend only needs `local`, `send_to`, `recv_from`; reliability is on top | reachable |
| Processes and machine | `crates/engine-host/src/` `spawn`, `temp_dir`, `machine.rs` | Child processes and a machine probe; a port may have neither (a game builds without tools) | gap: `spawn` has Windows and Linux paths only |
| Packaging | `crates/engine-package/src/lib.rs` `TARGETS` | A target row and the build, signing and upload steps of the platform; the engine's zip is not an installable | gap: targets are a fixed list; the owner's kit decides the rest |

## How to start

1. Make a repository for the port. Depend on the engine crates by git, pinned to a commit
   (the engine's `Cargo.lock` hash rules apply to your build too).
2. Write the host: load a scene, step `Sim` with `Sim::run`, feed inputs, extract and draw,
   play sound through `Player::with_backend`. `crates/engine-cli/src/render.rs` is the
   reference host; `crates/engine-audio/tests/fixtures/outside-device` is the smallest
   example of a replaced part.
3. Prove it the same way as any platform: headless run of `examples/drift.scene.json` for 1,000
   ticks at seed 1 must give the drift hash in CLAUDE.md. Run `sproutyard device-check` on the
   device where the command can run (PACKAGING.md).
4. Keep kit code, names and numbers out of this repository, its pull requests and its docs.
   Where the engine lacks a seam, make a generic engine change and say only what it does.
