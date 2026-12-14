# 0590: The `web` package target: a folder for a static host

Date: 2026-12-14. Status: accepted. Package PLT-2 (stage three). Focuses 1, 2, 3.

## Decision

- `package_build` gets target `web` (`engine-package` module `web`): `cargo build -p
  engine-web --lib --target wasm32-unknown-unknown --profile web`, then `wasm-bindgen --target
  web` at the version `Cargo.lock` pins (a mismatch refuses the build, since the glue and the
  module come from the two halves of one release). Builder `wasm_bindgen`.
- The folder: `index.html` (`crates/engine-web/web/play.html`), `engine_web.js`,
  `engine_web_bg.wasm`, `env.js`, `game.pack` with the same prepared results as desktop
  (textures fall back to uncompressed where the browser lacks BC), licenses of the crates
  linked into `engine-web` for wasm32, credits, `README.txt` on hosting, and
  `game.package.json` with `page`, `pack`, `module_bytes` and `module_gzip_bytes`.
- The page reads `game.package.json` for its pack and entry scene, so the folder plays as
  uploaded with no query string; query parameters still override.
- `--target all` leaves `web` out (like the server): it is a different kind of build, minutes
  long, and existing `all` runs stay as they were.
- Refused: a game with its own Rust binary (the page links the engine's modules only), a game
  with TypeScript jobs (wasmtime has no WebAssembly build; part `jobs`), and `loose` (a page
  has no disk; files come from the pack).
- No smoke run in `package_build`: playing needs a browser. The engine-web browser test
  `packaged_folder_plays` serves a packaged Cloudstep folder and checks its native hash; CI job
  `web` builds that folder with `package_build`.

## Measured (Cloudstep, cloud machine, headless Chromium with SwiftShader WebGPU)

Module 23.8 MB, 6.7 MB gzipped; the pack 12.4 MB; ready to play about 0.6 s after the page
opened from a local server (download excluded).

## Rejected

- A zip-in-the-page or one-file HTML (module and pack inlined as base64): a third larger, and
  hosts already compress.
- A service worker for offline play: hosting stays a plain upload; later if wanted.
