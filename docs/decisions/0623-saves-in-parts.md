# 0623: Saves in parts: a manifest beside a folder of content-named parts

Date: 2026-12-10. Status: accepted (package SHP-10). Focuses 1 (modularity), 3
(performance).

## Context

A save is one `.msave` file replaced as a whole with a backup (decision 0076). A world of
thousands of cells or tiles, of which a few changed, rewrites everything at every save.
The package asks for parts that are written only when their content changed, a crash at
any step that leaves the old save or the new one, migrations per part, and slots,
autosave and the script calls unchanged.

## Options

1. A folder per slot holding a manifest and parts named by key, overwritten in place: a
   crash between two part writes mixes old and new parts.
2. Parts named by key and version, with a second copy for the write in flight: two copies of
   everything that changed, and a rule for which copy a manifest means.
3. Parts named by their content (key, save version, 16 hex characters of SHA-256) in
   `<slot>.parts/`, never overwritten; the manifest is the slot's `.msave` file as today,
   whose body ends with the list of parts. A save writes the parts whose name is not on
   disk yet, then replaces the manifest with the existing backup rename; parts that
   neither the new manifest nor its backup names are removed last.

## Decision

Option 3.

- **Where a part comes from.** A module registers part functions with the registry
  (`Registry::add_parts`, `engine_core::parts`): `split` takes data out of the scene being
  saved and returns it as keyed parts, `join` puts parts back into the scene before it is
  restored. Both are plain function pointers that work on the scene value (resources and
  entities as JSON), because the large state of the existing modules (crowd rows, fluid
  cells, kept world cells) already lives in the scene as strings. They run on the writer
  thread and at load, never in the tick. A world whose modules split nothing writes the
  same single file, byte for byte, as before.
- **The file.** Magic line `MARIONETTE-SAVE 2` only when there are parts (an older engine
  then refuses the save instead of loading it without them); the header line gains `parts`
  (count) and `part_list_bytes`, so a slot menu still reads one short line; the body ends
  with the part list (key, version, bytes, SHA-256), covered by the header's checksum.
- **Writing.** Planned as a list of steps (each part, the manifest's temporary file, the
  two renames, folder flushes, removals), then run in order. A test runs every prefix of
  that list and loads the slot each time: it is the old save or the new one, never mixed.
- **Reading.** Every part named by the manifest is read and checked against its size and
  checksum; a missing or damaged part makes the manifest unusable and the backup is tried,
  exactly as for a damaged single file.
- **Migrations per part.** A part keeps the save version it was written at, also when a
  later manifest reuses it unchanged. At load the scene is migrated from the manifest's
  version, then each part is handed to `join` with a callback that migrates a scene
  fragment from the part's own version. Rust steps see that fragment, not the whole scene.

## Consequences

- Writing grows with what changed; the writer thread still hashes every part to name it
  (cheap next to building the scene text it already builds), and the tick pays only for the
  existing copy.
- Loading reads every part: loading grows with the world, saving does not.
- Deleting a slot removes its parts folder; the stale-temporary sweep covers parts folders.
- Old single-file saves load unchanged; the save crate's `prepare` refuses a save with
  parts (use `restore`, which has the registry).
