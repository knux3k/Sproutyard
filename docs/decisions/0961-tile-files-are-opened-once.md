# 0961: A ground tile file is opened once, without asking first whether it is there

Date: 2026-12-26. Status: accepted. On decisions 0563 and 0898. Focus 3 (performance).

## Problem

Making a tile asked whether its file was there (`files::exists`), then read it. A tile with no
file is made from the recipe or the noise, so the question is needed, but on Windows the
answer opens the file and closes it again, and opening is most of the cost of a small file.

## Decision

`engine_host::files::read_if_there` opens the file and reads it, and answers `None` when it is
not there. Tiles are read with it, for the loaded ground, the coarse samples and far views.

- It answers as `exists` then `read` did. Laid folders, packs, mods and the player's language
  go through the same search, once. A folder with a tile's name counts as no file. A file that
  is there and cannot be read is the same error; only then is the disk asked again.
- Tiles were already read on the job pool and added in (x, z) order (0898 for coarse samples),
  so errors keep their order.

Not built: one packed file for all tiles. It needs a format, a way to keep it in step with
loose tiles while a world is edited, and rules for mods that replace one tile. A packaged
game already reads its tiles from one pack.

## Results

1,024 tiles under a 512 x 512 field, per tile file (`strace`, Linux):

| | Before 0898 | With 0898 | Now |
|---|---|---|---|
| Looked up by name | 2 | 1 | 0 |
| Opened | 1 | 1 | 1 |

The scene is made in about 67, 23 and 22 ms on 4 cores of a Linux container, where a lookup
costs microseconds; the gain on Windows is not measured here. State hashes are the same.
