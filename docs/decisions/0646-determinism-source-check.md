# 0646: The determinism source check

Date: 2026-12-06. Status: accepted. Package TLS-12. Focuses 1 (modularity, including custom
code), 3 (performance).

## Context

ARCHITECTURE.md ("Determinism") forbids the wall clock, hash map iteration, platform float
functions, unseeded randomness and threads of their own in simulation code. Only review held
the list. The first read of the tree found a rule broken: 2D physics turned every kinematic
body's rotation into an angle with the standard library's `atan2` each tick, while the text
said it happened only at load.

## Decision

- An operation, `state_source_check` (group `state`, beside the hash tools; the `core` preset
  that holds `test` has no room left in its listing size, decision 0657), not only a
  repository test, so a
  game's own Rust module can be checked the same way. Its configuration
  (`determinism/source-check.json`, format `marionette.determinism-source`) names the folders
  and an allow list of `{file, token, reason}`, as the `unsafe` list has. An entry that no
  longer matches is reported as stale.
- The check is lexical: tokens per line (`Instant::now(`, `HashMap`, `.sin(`, `f32::sin(`,
  `rayon::`, glam helpers that call trigonometry inside, and so on), with comments and
  `#[cfg(test)]` items left out. It cannot see through a function call into another crate;
  that is what the hash matrix (0647) is for. A false finding costs one allow line with a
  reason; a missed one is caught by the matrix.
- Scope: every crate that registers a module (they run systems in the tick) plus the example
  game modules. `marionette-synth` and the renderer are output only and stay out.
- `mul_add`, `sqrt` and `+ - * /` are exact on every machine (IEEE 754 correctly rounded;
  Rust never fuses on its own), so they are not listed. `powi` is: LLVM may expand it into a
  different chain of products in an optimised build.
- Fixed in the same change: 2D physics takes `atan2` from `libm`, as rapier's
  `enhanced-determinism` does inside; the factory benchmark squares with a product instead of
  `powi(2)` (the same bits). No pinned hash changed.

## Consequences

Adding a forbidden token to a simulation crate fails `cargo test` with the file, line, token
and a fix. Hash maps used only for lookups each carry a line saying so.
