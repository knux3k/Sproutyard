# 0981: Notices no crate folder shows

Status: accepted. Builds on 0590 (the `web` package) and 0790 (notices of code taken in).

## Problem

`THIRD-PARTY.txt` gathers the license files at the top of every linked crate's folder. That
misses code whose license asks for a notice all the same: C sources inside a crate (QuickJS in
`rquickjs-sys`, meshoptimizer), the C library linked into the web module, crates published
without their license text, and the Rust standard library, which `cargo metadata` does not list.
Crates under the MPL also need a pointer to their source.

## Decision

- `crates/engine-package/notices/BUNDLED.txt` holds those notices, and every package's
  `THIRD-PARTY.txt` ends with it.
- One file for all targets. A Windows package then names a C library only the web module links,
  which does no harm; a list per target could leave one out.
- It is written by hand. When a dependency with C code is added or changed, look at its folder
  and add its notice here.
- The web pages of the browser games show these files behind "Credits and licenses", together
  with a line saying that the game was made with AI.

## Checked

The test `packaged_licences_carry_the_font_licence` looks for one holder of each sort.
