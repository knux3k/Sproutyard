# Frozen fixtures

One file per format and version, copied from a real file when that version was current.
`manifest.json` lists each with its SHA-256; `crates/marionette-cli/tests/frozen_formats.rs`
checks that every file is listed, that none changed, that every format constant in the code
has a fixture, and that the engine still loads each one.

- Never edit a fixture. A format change adds `<name>.v<N+1>.<ext>`, a migration and a manifest
  row, and leaves the old files as they are.
- Add one: copy the file, add its row (`sha256sum <file>`), run the test.
- A new `FORMAT` constant in the code fails the test until it has a fixture or an `exempt`
  row that says why.
