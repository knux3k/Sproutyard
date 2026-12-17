# 0761: The rooms script ignores a use of a thing that is already gone

Status: accepted

## Problem

The nightly soak (`starter-rooms`, seed 48, tick 82,916) ended with a script error:
`script.no_entity: entity 437 does not exist` from `engine.destroy` in `used`. Two "used"
messages for one key can arrive in the same tick; the first takes the key and destroys it,
the second then destroyed it again. A made rooms game logs a script error and, on a build
that treats script errors as failures, stops the soak.

## Decision

`used` returns at once when the thing's entity no longer exists. The template
(`crates/engine-starter/src/templates/rooms/game.ts`) and the example game's copy carry the
same two lines. The made-game digest in `tests/starter.rs` moves because the script text is
part of it; nothing else about the made games changed.

## Consequences

- `sproutyard stability --mode starter-rooms --seed 48 --ticks 100000` fails before and
  passes after (it ran 135 s, so it is not a unit test; the nightly soak is its guard).
