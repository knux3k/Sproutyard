# 0712: A background write can make its own bytes

Status: accepted

## Context

Decision 0708 moved the disk flush of a save off the frame, but the caller still had to hand
over finished bytes. For a large save, turning the snapshot into text costs more than the
flush: several milliseconds on the frame that saves. The snapshot itself must be taken on the
frame, because it reads the world, but the text can be made anywhere once the snapshot is an
owned value.

## Choice

- `marionette_host::write_made_later(target, backup, make) -> WriteTicket` takes a
  `FnOnce() -> Result<Vec<u8>, String> + Send + 'static` instead of bytes. It runs where the
  write runs: on the writer thread when background writes are on, inside the call otherwise,
  so headless runs and tests behave as before.
- An `Err` from `make` is that write's result and leaves the target as it was. A panic in
  `make` is caught and reported the same way, so the writer thread and `flush_writes` keep
  working.
- Order, results and flushing are those of `write_replacing_later`: both go through one queue.

## Consequences

A game snapshots its state on the frame into an owned value (or shares it behind an `Arc`) and
moves serialising, compressing or uploading into `make`. Work in `make` must not touch the
world; it only sees what was moved into it.
