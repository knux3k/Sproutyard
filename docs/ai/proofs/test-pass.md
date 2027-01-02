# Proofs: full test pass (2026-12-16 to 2027-01-01)

Run on GitHub's runners unless a line says otherwise. What is listed here ran; anything else in
`UNVERIFIED.md` is still unchecked.

## Runs on the frozen commits (6bd5365, later 2e1fb7e)

- CI, the stability soak with 3 seeds, determinism, hostile input, corpus and dependency audit.
- One desktop GPU (RTX 2080, 2e1fb7e): render and 3D UI tests 457 passed, 0 failed; stability
  227 to 229 of 229.
- Found and fixed: #492 (rooms double use, `debug_draw` lock, placed assets softened), #502 (the
  Android device check stops at a dead process and prints its log), #508 and #517 (missed
  timing budgets).
- Still open on that card: the moving-scripts budget (18.0 to 19.4 ms against 18) and the
  starter arena's tick p99.

## Later finds (2027-01-01)

- Android: a quick reopen of a closed game found the old process still running (#669, 1001).
- Android 16 emulator: its low-memory killer ended the game and other apps in two CI runs. The
  game held about 120 MB either way; the emulator now gets 6 GB and settles first (#669).

## Mutation sample (cargo-mutants 27.1.0)

A sample, not the full run: a full `engine-core` or `engine-nav` run does not fit a runner's six
hours (6875 and 4567 mutants). Shards were taken round-robin, with test opt-level 2. A "missed"
mutant means the tests of that package did not notice it; other crates' tests might.

| Crate | Tested | Caught | Missed | Timeout | Unviable | Note |
|---|---|---|---|---|---|---|
| engine-core | 437 | 256 | 161 | 1 | 19 | two of 12 shards, both cut off at 350 min |
| engine-nav | 571 | 390 | 159 | 9 | 13 | two of 16 shards, complete |
| engine-net | 440 | 231 | 179 | 5 | 25 | one of 8 shards; a second lost its runner |

The `engine-net` row overstates the misses: `join-code` is off by default, so `noise.rs` and
`code_link.rs` were not compiled and every mutant in them "survived". With the feature on and
`engine-relay`'s `join_code` tests beside the crate's own, `noise.rs` gave 101 mutants, 90
caught, 3 missed, 8 unviable. Two of the three change a counter that is never read again; the
third (one nonce for every datagram) was a real gap and now has a test. The weekly workflow
now passes the feature and those tests.

`code_link.rs`, measured the same way, gave 254 mutants: 115 caught, 121 missed, 17 unviable,
1 timeout. Most misses are in its timers and in the handling of relay and peer messages, and
are not triaged.

Tests added for what was really untested: the colour filter, the flash-rate check, image and
mesh validation, half-float rounding, 2D occluders (#676), flat-grid clamping, octile costs and
the replay window and nonce of encrypted sessions. In the functions re-run afterwards, what is left
behaves the same as the real code, so no test can catch it. Most other misses are not triaged.

## Not checked

- Anything that needs a person: listening, a worn headset, a real agent client, two real
  networks, a store client, real phones and other GPUs.
- The rest of the mutants, including `engine-save` and `engine-input`.
