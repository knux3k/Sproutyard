# The web (PLT-2)

A game runs in a web page as WebAssembly: the same state hashes as a native build, drawn by
the engine's renderer through WebGPU, played with keys and mouse, with sound. Decisions
0587 (scripts), 0588 (simulation, files, clock) and 0589 (drawing, input, sound).

## Build and check

```bash
rustup target add wasm32-unknown-unknown            # once; QuickJS also needs clang
cargo install wasm-bindgen-cli --version <the wasm-bindgen version in Cargo.lock> --locked
scripts/web-build.sh                                # -> target/web/pkg, prints the size
SPROUTYARD_WEB_PKG=target/web/pkg cargo test -p engine-web --test browser
```

The browser test finds Chromium or Chrome on the path (or `SPROUTYARD_CHROME`) and skips
without it or without a build, unless `SPROUTYARD_REQUIRE_WEB=1` (CI job `web`). Its drawing
test also needs a native GPU (`WGPU_BACKEND=vulkan` with Mesa) and Node with Playwright
(`NODE_PATH` at a `node_modules` that has it); the browser draws with SwiftShader WebGPU.

## How a page runs a game

`crates/engine-web`: `mount_pack(bytes)` mounts the game's pack on `/game` (a page has no
disk), then `run_test("tests/play.test.json")` or `run_scene(file, ticks, seed)` returns
`{state_hash, tick, entities}`. `web/check.html` is the page the test loads; `web/env.js`
gives QuickJS the clock it asks for (scripts cannot read it). Engine code that measures time
takes `Instant` from `engine_host::time`, never `std::time` (it panics in a page).

To play: `web/play.html?pack=game.pack&scene=scenes/main.scene.json` next to the build. It
calls `Game.start(canvas, scene, seed)` and `frame(now)` each animation frame; keys go in by
`KeyboardEvent.code` (`key:KeyW`), the cursor through `pointer(x, y, inside)` and the left
button through `left(down)` (screen panels and `UiButton` clicks, as the desktop window does),
sound starts on the first key or click.

Engine code that must run in a page does not block: GPU set-up is `Gpu::request(..).await`,
readback `read_pixels_async`, error scopes go through `gpu::scope_error`. Shaders take
derivatives (`dpdx`, `textureSample`'s implicit ones) only in uniform control flow: browsers
reject a shader that does not, though wgpu's native compiler accepts it.

## Limits

- No TypeScript jobs yet (they run in wasmtime): part `jobs` pending.
- No saves yet (part `saves`: the save store writes files; browser storage needs a seam).
- One camera to the screen: camera layouts, camera images and shots are not drawn yet.
- No gamepads, touch or text entry in a page yet; no child processes, no threads (one core),
  no ray tracing (WebGPU has none), no BC7 textures (the compressor is C).
- Module size: about 23 MB, 6.5 MB gzipped with the renderer and sound; the simulation
  alone started in about 80 ms in Node on a cloud machine.
