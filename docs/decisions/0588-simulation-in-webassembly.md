# 0588: The simulation in WebAssembly, files from a pack in memory

Date: 2026-12-14. Status: accepted. Package PLT-2 (stage one). Focuses 1, 2, 3.

## Decision

- A new crate `engine-web` builds the simulation for `wasm32-unknown-unknown` (a `cdylib`
  for pages, an `rlib` so native tests run the same code). Its module list is the standard
  one in the same order, minus the development console (a tools feature) and TypeScript jobs
  (they run in wasmtime, which does not build for a page; part `jobs` of PLT-2 is pending
  until jobs run in the browser's own WebAssembly with a budget check). A scene that uses a
  job is refused at load like any unknown component.
- A page has no disk: it fetches the game's pack and hands the bytes to
  `engine_host::files::mount_memory` on the folder `/game` (decision 0558). Every loader
  already reads through that layer, so no loader changed.
- `std::time::Instant::now` panics in a page. Engine code that measures time takes
  `Instant`, `SystemTime` and `UNIX_EPOCH` from `engine_host::time`: the standard library's
  on every other target (no change there), `web-time` (`performance.now()`) in a page.
  Nothing in a tick reads the clock, so hashes are untouched.
- Exports (wasm-bindgen, no `unsafe` in our code): `mount_pack(bytes)`, `run_test(file)` and
  `run_scene(file, ticks, seed)`, each returning `{state_hash, tick, entities}` as JSON.
- Proof: `cargo test -p engine-web --test browser` serves the build, `web/check.html` and
  one pack per game from a small local server and loads the page in headless Chromium; the
  hashes must equal a native run's (the CI job `web` sets `SPROUTYARD_REQUIRE_WEB=1`). The
  native side is pinned by `--test native` (drift hash and the proof games' own hashes).
- Profile `web` (size first, fat LTO) and `scripts/web-build.sh`, which checks that the
  installed `wasm-bindgen-cli` matches `Cargo.lock`.

## Rejected

- Building the agent crate for the web: it carries tools, the renderer's texture compressor
  (C, no WebAssembly build) and the MCP server. A page needs the simulation only.
- Exporting functions by hand (`#[no_mangle]`): that is `unsafe` under the 2024 edition and
  would need the owner's review; wasm-bindgen generates the same exports safely.
- Emscripten or WASI targets: they bring their own C runtime and file system, which the pack
  layer already replaces.

## Measured (Linux x86-64 cloud container, Node 22, profile `web`)

Module 20.5 MB, 5.6 MB gzipped. Load and compile 70 to 80 ms, pack mount 2 to 20 ms. Drift
1,000 ticks 234 ms; scripted example 350 ms; Cloudstep play (760 ticks) 646 ms; Lantern
Keeper play (420 ticks) 334 ms.
