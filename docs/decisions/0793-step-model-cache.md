# 0793: STEP models are converted once and read from a blob

Status: accepted (AST-18).

## Problem

Reading a STEP building takes seconds (2.7 s for a made 44-solid test building, 9.5 s for a
146-solid one) and memory of about eleven times the file's size. A game that keeps the STEP file as its only copy must not
pay that on every start, and a packaged game must not carry the reader at all.

## Decision

- `engine_assets::step_cache` keeps a STEP file's model as a blob: materials, parts (material,
  node, transform, positions, normals, texture coordinates, triangles), rig nodes and notes,
  little-endian, every float as its bits. Magic `SYCM`, format `VERSION` 1.
- The key is SHA-256 over the format version, the engine version, the file's bytes and its
  import settings sidecar (empty when it has none). An edit of either makes a new key, so no
  blob goes stale. Reader changes between releases bump `VERSION`; the pinned blob test of
  `shed.step` fails when the reader's output changes, so the bump is not forgotten.
- A load looks in a mounted pack (`step/<key>`, decision 0559), then the disk cache
  (`SPROUTYARD_MODEL_CACHE`, else `sproutyard/models` in the user's cache folder; `off` turns
  it off; least recently used files go past 1 GB), then reads the file and writes the blob.
  A damaged or cut blob is refused and the file is read again.
- The reader is the feature `step` of `engine-assets`, no longer on by default there. The CLI,
  Studio and `engine-agent` turn it on (and `engine-sdk` offers it as `step`); the runtime
  feature list of a packaged game leaves it out. `package_build` writes each STEP file's blob
  into the pack. A packaged binary that misses a blob says so and names the fix: package again.
- `engine_assets::disk_cache` holds the folder, write and eviction code that the texture block
  cache and this cache share.
- `step_cache::reads()` counts STEP reads, so a test shows that a second load read none.

## Consequences

- A cached load costs reading and hashing the file plus reading the blob: 0.008 s for the
  44-solid test building and 0.037 s for the 146-solid one (release build). For a large file
  the hash is most of it. A pack holds the STEP file as well as the blob, since the key is
  made from it.
- STEP parts now carry zero texture coordinates (one per vertex): the renderer reads one per
  vertex, and drawing a STEP model failed without them.

## Rejected

- Keying by path, size and time: cheaper, but a copied or restored file could load an old
  model.
- Caching the reader's own parts instead of the model: the cache would need the reader's types
  in a build that has no reader.
