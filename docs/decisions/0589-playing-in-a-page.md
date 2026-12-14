# 0589: Playing in a page: WebGPU, keys, Web Audio

Date: 2026-12-14. Status: accepted. Package PLT-2 (stage two). Focuses 1, 3, 4 (graphics).

## Decision

- `engine-web` gets a player for a canvas (`play.rs`, wasm-bindgen class `Game`): the page
  calls `Game.start(canvas, scene, seed)`, then `frame(performance.now())` from
  `requestAnimationFrame`. Ticks are paced by `engine_render::Pacer` as on desktop (real time,
  capped catch-up), and the frame is drawn by the engine's own `Renderer` on a WebGPU surface
  made from the canvas. `web/play.html` is the page: a loading line, the canvas, key and mouse
  listeners, focus loss releasing held keys.
- Input: `KeyboardEvent.code` is the desktop window's key name (`key:KeyW`, `key:Space`,
  `key:ArrowLeft`), mouse buttons are `mouse:Left/Middle/Right`. They are queued as recorded
  inputs for the next tick, so a page's recording (`Game.recording()`) replays natively. The
  cursor feeds the `pointer.*` and `window.aspect` actions through `PointerFeed`, and a left
  press goes to a screen panel (`ScreenPress`) or the top-most `UiButton` (`button_top`, now
  public) exactly as in the desktop window (decisions 0512, 0525).
- Sound: `engine_audio::Player` on Web Audio (the device library's `wasm-bindgen` feature),
  started by the page's first key or click, because browsers refuse audio before one.
- The renderer builds for `wasm32` without its desktop extras (BC7 compressor, meshoptimizer,
  clipboard). Engine changes that this needed, all generic:
  - `Gpu::request` (async); `Gpu::new` is it blocked on, natively only. Error scopes are
    popped through `gpu::scope_error`, which waits natively and, in a page where nothing may
    wait, lets the error reach the browser console.
  - `Offscreen::read_pixels_async`: a readback awaited instead of polled.
  - The PBR and crowd shaders take the screen derivatives for normal maps before the branch on
    the normal-map bit. WGSL allows derivatives only in uniform control flow; browsers enforce
    it, wgpu's own compiler did not. Reference images are unchanged.
  - The kept upload buffers for instance data (decision 0416) are not used in a page: they did
    not come back from the map callback there, and a new mapped buffer every frame ran the
    browser out of mapping memory within a second (wgpu's web backend leaves dropped buffers
    to the garbage collector). The queue path writes the same bytes.
  - The desktop loop (`run_windowed`, `Presenter::new`) is for desktop targets only.
- Proof: `cargo test -p engine-web --test browser` test `browser_draws_like_native`: the
  page pictures Cloudstep after 60 ticks through WebGPU (SwiftShader in headless Chromium)
  and the picture is within the reference-image tolerance of the same picture drawn natively
  (`engine_web::picture`, the same code); then the page plays live, Playwright presses Space
  and ArrowRight, the recording holds `jump` and `move_x`, and a sound started.

## Pending

Saves in browser storage (part `saves`): `engine_save::SaveStore` writes files (atomic
renames, backups, parts); a page needs a storage seam under it first. Threads: none (one
core); a page served with cross-origin isolation headers could use workers later.

## Rejected

- Drawing with WebGL 2: no compute, storage buffers or the renderer's other WebGPU features;
  every browser that matters ships WebGPU now.
- Reading the canvas back with `toDataURL` for the test: headless Chromium's SwiftShader
  canvas reads back empty; an offscreen picture read through a buffer is the same code
  natively.
