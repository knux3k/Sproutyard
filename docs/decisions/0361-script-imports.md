# 0361: Scripts import each other with relative paths, prepared before any script runs

Date: 2026-12-02. Status: accepted. Package SCR-2. Focuses 1 (modularity), 2 (limited
context), 3 (performance).

## Context

Every script was its own ES module with no module loader, so `import` failed and shared code
was copied into each script (gap G13). Kits and templates need one place for shared code,
and every copy costs tokens when an agent reads or changes it.

## Options

1. A loader that reads files when QuickJS asks for them. Small, but a missing file or an
   import outside the project surfaces as a JavaScript exception text inside the importing
   script's load error, with no stable code or line.
2. Read, strip and resolve the whole import graph in Rust first, then give QuickJS a loader
   that only looks names up in that prepared store.
3. Bundle all files into one module per script. Loses one-instance-per-file and makes
   error positions harder.

## Decision

Option 2 (`crates/marionette-script/src/imports.rs`).

- Only `./x` and `../x`, with or without `.ts`, resolving inside the project: the nearest
  folder at or above the scene's folder with `marionette.json`, else the scene's folder.
  Refusals, each naming the importing file, line and column: `script.import_missing`,
  `script.import_outside`, `script.import_bare` (packages, absolute paths),
  `script.import_dynamic` (`import()`). A syntax error in a helper keeps `script.syntax`,
  names the helper and says which file imported it on which line. The check is on path
  parts; a symbolic link inside the project that points out of it is followed.
- A module's name is its path from the scene's folder, normalized, so one file has one
  name and QuickJS keeps one instance per script host. Entry scripts load through the same
  loader (`JS_LoadModule`), so a script that is also imported is still one instance.
- Helper top levels run inside the importing entry's load call, under the same work budget
  and memory limits.
- Top-level `let` and `var` (also exported) are warnings, `script.module_state`: in the
  `script_reload` output, from `marionette_script::warnings`, and as `script_warning`
  events at load. Not refused. `var` inside a top-level block is not detected.
- `script_reload` rebuilds everything as before and now lists `changed` files (by code) and
  the scripts that `reached` them through imports. Reload cost is unchanged: one strip per
  file.
- Imports used only as types disappear in stripping, so a types-only file is never loaded.

Owner of the data: the prepared `Store` (JavaScript text and line tables per module) sits in
an `Arc<Mutex<..>>` shared by the script host and the loader installed on its runtime; the
loader copies a module's text out before handing it to QuickJS, so the lock is never held
while JavaScript compiles or runs.

## Consequences

Modularity: shared helpers and kits are possible, imported by path. Limited context: a
helper is read once instead of once per script. Performance: one extra Rust-side pass per
file at load; ticks are unchanged (a test shows the same `state_hash` for the same logic
inlined and imported). No new `unsafe`; rquickjs's `loader` feature turned on. Job
TypeScript still has no imports (separate compiler; a follow-up).
