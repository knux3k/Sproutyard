# 0759: TypeScript jobs in a page run in the browser's own WebAssembly

Date: 2026-12-16. Status: accepted (package PLT-2, part `jobs`). Focuses 1 (modularity),
3 (performance). The number is the first free one after a clash on 0754 (two pull requests took it at once); PLT-2's own numbers
(0587 to 0590) are used up.

## Context

A job file compiles to a WebAssembly module, and natively wasmtime runs it. wasmtime does not
build for WebAssembly, so the web build left the jobs module out and the web package refused
games with jobs. A page already has a WebAssembly engine: the browser's.

## Decision

- `engine-jobs-ts` keeps one runtime (`runtime.rs`: arguments, chunking, memory layout,
  results, diagnostics) over two small backends with the same surface (`Backend`: the compiled
  module and its idle instances; `Slot`: one instance's memory and calls): `runtime/native.rs`
  with wasmtime, `runtime/web.rs` with the browser's `WebAssembly.Module`, `Instance` and
  `Memory` through `js-sys`. Picked by `target_arch`; wasmtime is a native-only dependency.
  No unsafe code.
- The same compiled bytes and the same host functions (`math` from `libm`, `noise` from the
  core, `env.trap`, `env.to_int32`) on both sides, so results are bit-equal: the swarm example
  reaches its pinned native hash in headless Chromium.
- JavaScript objects cannot cross threads but a `JobProgram` must (it sits in a scene
  resource), so the web backend holds only a number; the module, its imports object and its
  instances live in a table owned by the page's one thread, removed when the program drops.
- A trap raised by `env.trap` is noted in a thread-local cell and thrown; the caller turns it
  into the same `jobts.trap` diagnostic as natively.
- The web build lists `JobsModule` in the native order; `package_build --target web` no longer
  refuses games with jobs.
- `Project::find` (where job imports resolve) folds the path by its words when the game comes
  from a mounted pack, which has no folder to canonicalize.

## Limits

- A call in a page cannot be interrupted: the time limit (`jobts.timeout`) is not enforced
  there, so a job that never ends stops the page, as an endless script loop does.
- One thread: chunks run in order (results never depended on the thread count).
- Modules compile on the calling thread (`new WebAssembly.Module`); job modules are a few
  kilobytes, far under the browsers' limit for that.

## Rejected

- A WebAssembly interpreter written in Rust (such as wasmi) inside the page: it would also run
  natively and allow a time limit, but jobs exist to be fast, and an interpreter inside a
  WebAssembly module is many times slower than the browser's compiler.
- Fuel counters compiled into every loop for a page-only time limit: a second code path in the
  compiler for one target; later if pages need it.
