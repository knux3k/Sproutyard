# 0558: Pack files, mounted through the file layer

Date: 2026-12-14
Status: accepted (roadmap package AST-12)

## Decision

1. A pack is a file format of the project's own (`engine_host::pack`): a 48-byte header
   (magic `SYPACK\r\n`, version 1, table offset and length, table CRC-32, entry and blob
   counts, header CRC-32), the blobs back to back, then the table: one 64-byte record per
   blob (offset, stored and raw length, codec, CRC-32 of the stored bytes, SHA-256 of the raw
   bytes) and the entries (kind, name, blob), sorted by kind and name.
2. Blobs are content-hashed: files with equal bytes share one blob, and the SHA-256 is the
   blob's identity. Blobs follow the sorted names, so the same files always give the same
   bytes and changing one file changes that file's blob only (`packed_game` test).
3. A blob is stored or raw-deflated (miniz_oxide); the writer deflates a blob when that saves
   at least an eighth. Lengths are checked against the pack's size before any allocation;
   a deflated blob is bounded by its recorded raw length, at most 1 GiB.
4. Integrity: the header and table CRCs are checked when a pack opens, every blob's CRC on
   every read. A damaged pack gives an `InvalidData` error that starts `pack.corrupt` and names
   the pack and the entry. `Pack::check` (operation `package_pack_check`) also reads every
   blob back against its SHA-256. A unit test flips every byte of a pack and cuts it at every
   length: each is caught or harmless, none panics.
5. `engine_host::files::mount_pack(game_folder, pack)` mounts a pack on a game folder,
   `mount_memory` a pack held in memory (the memory root, for a machine with no disk to
   read), `unmount` takes them off. Lookup order, top first: laid folders (mods), mounted
   packs (last mounted on top), the folder itself. Every loader already reads through the
   layer (decision 0563), so none of them changed.
6. A packed file is read whole; `files::open` (streamed music) gets the checked bytes in
   memory instead of a file handle. Pack reads take no open-file place: the pack's own handle
   is shared behind a mutex.
7. A pack is read only by the binary built with it (they ship together), so the format has no
   frozen fixture and no migration: a pack of another version is refused with its version in
   the message, and the game is packaged again.
8. With no pack mounted anywhere, a read costs one more relaxed atomic load: development and
   loose games load as before.

## Why

One file reads faster than thousands of small ones, keeps a store patch to the blobs that
changed, and lets a damaged install be told apart from a bug. A format of our own stays small
(about 450 lines with its writer and tests), needs no C library and no `unsafe`, and carries
the prepared results of decision 0559 beside the files.

## Focuses

Modularity: one more kind of root behind the same door; mods lay over packs unchanged.
Context: no new operation surface beyond one check. Performance: no cost when unused; CRC-32
per read is far below decode costs. Graphics: none directly; prepared data (0559) is the gain.

## Rejected

- Zip as the pack: per-file local headers, no content hashes, a central directory at the end
  only, and the zip crate's extras. Memory-mapping: needs `unsafe`.
- Checking every SHA-256 on every read: four to ten times the cost of a CRC for no gain over
  it against accidental damage; the full check is an operation.
