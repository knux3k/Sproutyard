# The web (PLT-2)

A game runs in a web page as WebAssembly: the same state hashes as a native build, drawn by
the engine's renderer through WebGPU, played with keys and mouse, with sound, TypeScript
jobs and saves. Decisions 0587 (scripts), 0588 (simulation, files, clock), 0589 (drawing,
input, sound), 0590 (the `web` package target), 0759 (jobs) and 0755 (saves).

## Ship a game as a web page

`sproutyard package <game> --target web` writes `dist/<game>-web/`: upload the folder to any
static host (it must serve `.wasm` as `application/wasm`; gzip or brotli quarters the
download) and open `index.html` over http or https, not from disk. `docs/ai/PACKAGING.md` lists
what the folder holds and what is refused.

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
fingers through `touch(id, phase, x, y)` as recorded `touch.*` actions with tap, drag and
pinch (decision 0591; a phone browser with WebGPU plays a web package), sound starts on the
first key, click or touch. `resume()` after the page was hidden skips the catch-up. Inputs are
recorded for `recording()` only after `record()` (`play.html?...&record`, decision 0774).

Jobs (decision 0759) run in the browser's own WebAssembly: `engine-jobs-ts` compiles the job
file as natively and hands the module to `WebAssembly.Module` (`runtime/web.rs`), with the
same host functions, so results are bit-equal.

Saves (decision 0755) go to the page's save folder in memory, `SaveStore::in_memory`. The
page puts the stored files back with `saves_restore(name, bytes)` before `Game.start`, and
after each frame stores what `saves_changed()` names (`saves_get(name)`, or a delete when it
is `undefined`) in IndexedDB, one transaction per frame; a transaction that fails or is
aborted hands its names to `saves_not_stored(names)`, so the next frame tries them again
(decision 0883). `play.html` does both; keys are
`<pack path>|<file>`. `Game.slots()` is the slot list as JSON. `check.html?...&saves=1` runs
scenes saving into a fresh folder in memory.

Engine code that must run in a page does not block: GPU set-up is `Gpu::request(..).await`,
readback `read_pixels_async`, error scopes go through `gpu::scope_error`. Shaders take
derivatives (`dpdx`, `textureSample`'s implicit ones) only in uniform control flow: browsers
reject a shader that does not, though wgpu's native compiler accepts it.

## Limits

- Jobs: no time limit in a page (a call cannot be interrupted), one thread.
- Saves: no quick save or load keys (F5 and F9 are the browser's).
- One camera to the screen: camera layouts, camera images and shots are not drawn yet.
- No gamepads or text entry in a page yet; no child processes, no threads (one core),
  no ray tracing (WebGPU has none), no BC7 textures (the compressor is C).
- Terrain and water (decision 0980) run in a page: `games/many-hands`, whose `web/index.html` is
  a page for any static host. The module is 26.8 MB with them, 7.6 MB gzipped.
- Size and start (Cloudstep, before them): module 23.8 MB, 6.7 MB gzipped, pack 12.4 MB; ready to play
  about 0.6 s after the page opened from a local server, download excluded. The simulation
  alone starts in about 80 ms in Node.
- Storage: browsers cap a site's storage and may clear it; the page does not ask for
  persistent storage. A private window may refuse IndexedDB: saves then last the visit.
