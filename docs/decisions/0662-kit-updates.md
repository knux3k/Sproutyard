# 0662: Kit updates never overwrite a game's edit

Date: 2026-12-02. Status: accepted (AI-5). Focuses 1 (modularity, custom code), 2 (limited
context).

## Decision

- `kit_add` copies a kit's files into the game, which owns them from then on. The project's
  `marionette.json` gets `kits.<name> = { version, files: { path: sha256 } }`, the hash of
  each file as the kit wrote it.
- Adding a kit again is the update. Per file: missing, or still equal to its recorded hash,
  is written; already equal to the new bytes is left; anything else is the game's (an edit,
  or a file the kit never wrote) and is kept, with the kit's new version written beside it
  as `<file>.kit-new` when it differs from what the game started from. The record keeps the
  hash the game started from, so the file stays `edited` in `kit_status`.
- `kit_status` lists each kit's added and available version and each file as `untouched`,
  `edited` or `missing`, with `newer_beside` when a `.kit-new` file waits.
- A folder without `marionette.json` is refused (`kit.no_project`); an unknown kit is
  `kit.unknown`.

## Why

- The game's code is the game's. An agent that tuned a kit script must not lose the change
  to an update, and a person reading the folder sees both versions side by side.
- Hashes in the manifest cost one line per file and need no copy of the original.

## Rejected

- A three-way text merge: the kit's old text is not kept, and a merge an agent did not ask
  for is harder to check than two files.
- Locking kit files read-only: kits are meant to be changed.
