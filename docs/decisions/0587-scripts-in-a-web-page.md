# 0587: Scripts in a web page run in QuickJS compiled with the engine

Date: 2026-12-14. Status: accepted. Package PLT-2 (spike). Focuses 1 (modularity), 3 (performance).

## Context

A game's TypeScript runs in QuickJS (decision 0022) with the engine's own math from `libm`.
A page has two ways to run it: the same QuickJS compiled to WebAssembly with the rest of the
engine, or the browser's own JavaScript engine under the same sandbox.

## Decision

QuickJS compiled with the engine. `rquickjs-sys` 0.14 already builds for
`wasm32-unknown-unknown` (a vendored libc and a shim; it needs `clang`), and its only import
from the page is a clock in microseconds, which `crates/engine-web/web/env.js` gives it.
Scripts cannot read that clock: their sandbox removes `Date` and `performance`.

The deciding test: the drift scene, the scripted example (`examples/scripted.scene.json`)
and the proof games Cloudstep and Lantern Keeper with their play recordings reach the same
state hashes in WebAssembly (Node and headless Chromium) as natively, and the native ones
equal the hashes the repository pins. All four did on the first run.

## Why not the browser's engine

Its `Math` functions, number printing and property order are the browser's, not ours: every
script call would need checking against native, per browser and version, and a game would
behave differently in a page than in its desktop build. Calls between WebAssembly and
JavaScript per entity per tick would also cost more than QuickJS's own calls. The price of
our choice is download size: QuickJS and the TypeScript stripper (oxc) are in the module;
prepared scripts (decision 0559) could drop the stripper later.

## Consequences

- One script engine on every platform; a script error reads the same everywhere.
- The module is about 20 MB, 5.6 MB gzipped (profile `web`), of which oxc is a large share.
