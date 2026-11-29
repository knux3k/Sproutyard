# 0215: Leaderboards and rich presence behind interfaces (`marionette-platform`)

Date: 2026-11-16. Status: accepted.

## Context

Games post weekly or per-level scores and show friends what a player is doing. Stores answer
leaderboard calls later over the network and can fail or not know a board; the game must then
keep its own local best. Like achievements (0213), the same game code must run without a store.

## Decision

- Trait `Leaderboards`: `find(board, create)` (create takes a `SortOrder` and a
  `ScoreDisplay`), `upload(board, score, keep_best, details)`, `download(board, RowRange)`
  (`Global`, `AroundPlayer`, `Friends`), and `poll()` returning `BoardEvent`s (`Found`,
  `Uploaded` with `changed` and `rank`, `Rows`). Every request gets exactly one answer, also
  on failure. Names under 128 bytes (`MAX_BOARD_NAME`), at most 64 detail integers
  (`MAX_DETAILS`): the strictest common store limits.
- Trait `Presence`: `set_presence(key, value)`, `clear_presence()`; keys and values up to 256
  bytes.
- `OfflinePlatform` implements both: boards in `<dir>/leaderboards.json` with the player as the
  only row-holder (`set_player`), presence in memory (readable for tests).

- `CloudFiles::modified(name)`: when a cloud file was last written (seconds since 1970),
  default `None`, so a game can prefer a newer copy from another machine. Offline returns the
  file's time.

## Alternatives

- **Callbacks per request**: closures held across frames need boxed trait objects and make
  ownership harder to follow; numbered requests and a polled event list are plain data.
- **Blocking calls**: a store round trip in a frame stalls it. Rejected.

## Consequences

- The Steam backend implements both on the flat API, plus the invite dialog, accepted
  invites (callback 333) and cloud file times. Those are `unsafe` C calls: they merge only
  after the owner's review. Callback struct offsets are checked against `repr(C)` mirrors in
  a test, packed like `CallbackMsg` (4 bytes except on Windows).
- Games keep their local best whenever an answer says `found: false` or `ok: false`.

## Owner review of the Steam backend calls (2026-11-29)

The `unsafe` in `marionette-steam` for leaderboards, rich presence, the invite dialog, accepted
invites and cloud file times was reviewed with the owner, who approved it. `marionette-steam`
was already on the C-call list (decision 0104); this adds calls, not a new kind of `unsafe`.

- What it is: calls into the Steamworks flat C API loaded at run time (`libloading`), one
  `read_unaligned` of the lobby id from the accepted-invite callback (333), and
  `CStr::from_ptr` on the friend name string it returns. Call results (find, upload,
  download) are copied by Steam into an owned buffer and read with bounds-checked safe code.
- Why safe Rust cannot do it: the Steamworks SDK is a C library; there is no Rust
  implementation of its protocol, and calling or reading C memory is `unsafe` by definition.
- Gain: none to measure; without it there is no Steam leaderboard, presence or invite at all
  (the offline backend stays the default and runs every rule).
- Invariants: every call goes through an interface pointer that was found non-null at start
  (start fails otherwise); strings passed in are owned `CString`s alive for the call; struct
  offsets are checked against `repr(C)` mirrors in a test, packed like `CallbackMsg` (4 bytes
  except on Windows); the raw callback read happens only for callback id 333, inside the
  dispatch loop while Steam holds the message; a null name pointer gives an empty string;
  nothing borrowed from Steam outlives the call that returned it.
- Any new Steam call or struct read needs the owner's review again.
