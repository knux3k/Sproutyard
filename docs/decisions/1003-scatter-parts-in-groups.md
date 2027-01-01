# 1003: Scatter saves changed cells in groups; a game can split before built-ins

Status: accepted

## Context

A save part is a file, flushed by itself (0623). Scatter made one per changed cell, so a
scatter with 2 m cells could write thousands of 60-byte files.

## Decision

- A scatter's changed cells go into at most 64 parts, `<entity>_g<n>`, where `n` is
  `cell / 32 % 64`. Fixed numbers: a cell never moves, so unchanged groups are not written
  again. Each line of a part is `<cell> <rows>`.
- Parts of one cell (`<entity>_<cell>`) from older saves still load. An older engine build
  refuses a save written with groups.
- The flushes stay as they were; only the number of files falls.
- `Registry::add_parts_first` puts a module's `split` ahead of those already added.

## Measured

Writing 2,300 parts of 60 bytes took 357 to 640 ms, 64 parts of the same bytes 13 to 22 ms
(release build, cloud Linux disk, two runs). Reading: 11 ms against 3 ms. Windows was not
measured.

## Not chosen

- One part per scatter: rewrites the whole scatter after any change.
- Reading parts on the job pool: with at most 64 parts a scatter there is little to gain.
