# 0707: Crash-safe file replacements off the frame in windowed runs

Status: accepted

## Context

`write_replacing` (decision 0077) flushes the new file to disk before renaming it. On a desktop
disk the flush alone can take tens of milliseconds, so a game that saves during play (an
autosave, a save at a story beat) drops a frame every time. Moving the write to a thread inside
a game is not enough: the frame that closes the window may save, and the process must not end
before that file is on disk. Headless runs, tests and agent sessions read a save on the tick
it was written, so they need the write to finish inside the call.

## Choice

- `marionette_host::write_replacing_later(target, bytes, backup) -> WriteTicket` does the same
  crash-safe replacement. Inline by default; after `set_background_writes(true)` it queues the
  write on one writer thread (`marionette-writes`), which writes in queue order.
- `write_result(ticket)` gives the result once it is finished, once. Unread results are bounded
  (`KEPT_RESULTS`, 64). `flush_writes()` waits for the queue; turning background writes off
  flushes first.
- The windowed run (`marionette run` with a window) turns background writes on for the run and
  off (flushing) before it returns. Headless runs never turn them on, so nothing they compute or
  write changes.
- When no thread can be started, or the writer is gone, the write happens inline: a save is
  never dropped.

## Consequences

A game calls `write_replacing_later` where it called `write_replacing` for saves made during
play, and reads `write_result` on a later tick for a failure message. A crash between queueing
and writing loses that save but, as before, never leaves the file unreadable.
