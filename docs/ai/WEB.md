# The web (PLT-2)

A game's simulation runs in a web page as WebAssembly and reaches the same state hashes as
a native build. Decisions 0587 (scripts) and 0588 (simulation, files, clock).

## Build and check

```bash
rustup target add wasm32-unknown-unknown            # once; QuickJS also needs clang
cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock> --locked
scripts/web-build.sh                                # -> target/web/pkg, prints the size
SPROUTYARD_WEB_PKG=target/web/pkg cargo test -p engine-web --test browser
```

The browser test finds Chromium or Chrome on the path (or `SPROUTYARD_CHROME`) and skips
without it or without a build, unless `SPROUTYARD_REQUIRE_WEB=1` (CI job `web`).

## How a page runs a game

`crates/engine-web`: `mount_pack(bytes)` mounts the game's pack on `/game` (a page has no
disk), then `run_test("tests/play.test.json")` or `run_scene(file, ticks, seed)` returns
`{state_hash, tick, entities}`. `web/check.html` is the page the test loads; `web/env.js`
gives QuickJS the clock it asks for (scripts cannot read it). Engine code that measures time
takes `Instant` from `engine_host::time`, never `std::time` (it panics in a page).

## Limits

- No TypeScript jobs yet (they run in wasmtime): part `jobs` pending.
- No drawing, input, sound or saves in a page yet: stage two of PLT-2.
- No child processes, no threads (one core), no ray tracing (WebGPU has none).
- Module size: about 20 MB, 5.6 MB gzipped; start about 80 ms in Node on a cloud machine.
