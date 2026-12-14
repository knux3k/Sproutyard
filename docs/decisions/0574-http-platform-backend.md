# 0574: A platform backend over a small HTTP interface

Status: accepted

## Problem

Games sold outside stores still want achievements, leaderboards and cloud saves. Steam is the
only network backend; other stores' libraries are not planned. The traits of `engine-platform`
(decision 0213, 0215) are the seam, so a game's own server needs one more implementation.

## Decision

- `engine_platform::HttpPlatform` implements `Achievements`, `CloudFiles`, `Leaderboards` and
  `Presence`. It keeps a local `OfflinePlatform` folder as the cache the game reads and writes
  at once, and mirrors changes to the server from one worker thread through a bounded queue
  (64 jobs; more are dropped and counted). A tick only does `try_send` and `try_recv`, so a
  dead, slow or lying server never blocks it. Remote state returns through `pump` (called by
  `poll`): unlocked ids are merged, a stat is taken only when the cache has none, a file only
  when it is newer than the cached one. Conflicts of a save folder stay `sync_dir`'s job.
- Each request has the transport's time-out; retries (4) happen on a transport error, 429 and
  5xx with doubling back-off from 250 ms to 8 s, no jitter (no random source in the crate).
  Other 4xx answers are final. Every board request gets exactly one answer, a failed one when
  the server cannot be reached. Closing the platform stops the worker between attempts.
- The interface is eight JSON routes under `/v1/` with `X-Player` and an optional bearer
  token; the table is in the `http.rs` module doc. Achievements are sent whole (ids merge on
  the server, stats replace), so a lost send is repaired by the next `store`.
- `Transport` is a trait with `send(&mut self, &HttpRequest)`; `Network` (cargo feature `net`,
  `ureq` + rustls, like the providers' one) is the real one. `reference::ReferenceServer` is the
  server for tests (in memory, faults on demand), usable in process (`Direct`) or on a
  127.0.0.1 socket (`serve`).
- Presence stays local: a bare server has nobody to show it to.

## Consequences

- Default builds gain no dependency; `net` adds `ureq`, already in the lock file.
- A file write that is dropped (full queue) or never reaches the server stays in the cache;
  `sync_dir` at the next start repairs it. `pull` downloads each newer file whole, bounded by
  `max_file` (4 MiB).
- Focuses: modularity (one trait seam), tokens (one table documents it), performance (no
  waiting on a tick), graphics (none).
