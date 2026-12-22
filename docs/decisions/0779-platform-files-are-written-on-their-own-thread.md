# 0779: Platform files are written on their own thread

Status: accepted. Amends 0213 (offline platform) and 0574 (HTTP platform).

## Problem

Since 0769 every file of the offline platform is flushed to the disk before it takes its name,
so a power cut leaves no empty file. The calls that do this (`store`, a cloud file's `write`, a
score's `upload`) are the game thread's, and a flush takes 2 to 5 ms on Windows: a quarter of a
frame at 60 Hz or more, for each file. The HTTP platform keeps its local copy the same way, so
the calls that promise never to wait did wait.

## Decision

- `OfflinePlatform` hands its files to one thread (`writer.rs`), started by the first write.
  Files are written in the order they came, flushed as before. A newer version of a file takes
  the place of one still waiting.
- `read`, `list` and `modified` answer from what is waiting first, so a game sees its own writes
  at once.
- A write that fails is the error of the next `store`, `write` or `delete`, once.
- `CloudFiles::flush` waits until everything is on disk. Dropping the platform does too.
- `sync_dir` flushes the cloud before it writes its base. The base says what the cloud has; were
  it on disk first, an older cloud copy would look like the newer one after a power cut.
- At most 64 MB wait. Past that a write waits for the disk, so memory stays bounded.
- Where no thread can be started (a web page) files are written at once.

## Alternatives

- No flush: the empty files after a power cut that 0769 removed.
- Skipping the flush of unchanged files only: a new score or save would still hold the game up.
- A thread per write: two versions of one file could finish in the wrong order.

## Consequences

- A power cut in the milliseconds after `store` can lose that change. The file before it stays.
- Another `OfflinePlatform` on the same folder sees files only once this one has flushed.
- Proof: `the_game_goes_on_while_the_disk_stands_still` and its neighbours in
  `crates/engine-platform/tests/platform.rs`.
