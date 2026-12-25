# Environment

## Platforms and toolchain

- Windows and Linux (x86_64). macOS is not a target but may work.
- Rust stable, 1.95 or newer (`rust-version` in `Cargo.toml`); Windows uses the MSVC toolchain
  (needs the Visual Studio C++ build tools).
- GitHub's checks use one fixed Rust version (decision 0783); a newer or older clippy finds other
  things. Check with the same one: `rustup toolchain install 1.101.0 -c clippy -c rustfmt`, then
  `cargo +1.101.0 clippy --all-targets -- -D warnings`.
- No other system libraries are needed on Windows. On Linux, windowed mode needs the usual X11
  or Wayland development packages for winit, and building needs the ALSA development files for
  cpal (`libasound2-dev` and `pkg-config` on Debian/Ubuntu: its build script runs even for
  headless builds); headless tests need no X11 or Wayland at run time. The default `gamepad`
  feature needs `libudev-dev` on Linux (decision 0172); build with `--no-default-features`
  plus the wanted features to leave it out.

## Commands

| Purpose | Command | Rough duration |
| --- | --- | --- |
| Build (debug) | `cargo build` | several minutes from clean (about 10 on one eight-core desktop with Windows); seconds when warm |
| All tests | `cargo test` | about 30 s warm (includes GPU tests) |
| Lint | `cargo clippy --all-targets -- -D warnings` | about 1 min warm |
| Format check | `cargo fmt --all -- --check` | seconds |
| Regenerate reference docs | `cargo run -q -p engine-cli -- docs` | seconds |
| Check reference docs | `cargo run -q -p engine-cli -- docs --check` | seconds |
| Frame-time benchmark | `cargo run --release -q -p engine-cli -- bench examples/showcase.scene.json --frames 2000 --size 1920x1080` | release build several minutes |

## Keeping the build cache small

- `CARGO_INCREMENTAL=0` avoids the incremental cache.
- The dev profile already uses line tables only for workspace crates and no debug info for
  dependencies (root `Cargo.toml`).
- Use `--release` only for benchmarks; `cargo clean` at the end of a session.
- A full debug build plus tests needs a few GB of free disk space.

## Machines without a GPU

GPU tests skip with a message when no adapter exists, unless `SPROUTYARD_REQUIRE_GPU=1` (CI sets
it), which turns a skip into a failure.

- Linux: install Mesa's Vulkan drivers (package `mesa-vulkan-drivers` on Debian/Ubuntu) for the
  lavapipe software rasterizer; `WGPU_BACKEND=vulkan`.
- Windows: the WARP software rasterizer ships with Windows:
  `WGPU_BACKEND=dx12 WGPU_ADAPTER_NAME="basic render"`.
- Run GPU tests with `cargo test -- --test-threads=1` on software rasterizers (WARP crashed
  with several concurrent devices).
  CI runs the same tests with cargo-nextest in four shares (`cargo nextest run --profile ci
  --partition hash:k/4`, `.config/nextest.toml`, decision 0746).

`WGPU_BACKEND` and `WGPU_ADAPTER_NAME` select the backend and adapter (substring match).

## Repository

The engine repository has no remote yet. CI (`.github/workflows/ci.yml`) runs fmt, build, tests
(software GPU) and clippy on Windows and Linux once the repository is pushed. Do not push,
publish or create remotes without the owner's approval.
