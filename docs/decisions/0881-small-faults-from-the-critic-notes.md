# 0881: Small faults left open from the critic notes

Date: 2026-12-24. Status: accepted. On decisions 0443, 0503, 0763, 0742 (kits).

## Problem

The whole-engine critic of 2026-12-22 listed about 125 medium findings, nearly all found by
reading. On 2026-12-24 a check against main found about 85 still open. These nine are small,
and a player, a game or an agent hits each one. Each one now has a test that failed on the
code before the fix:

| fault | test |
|---|---|
| `FixedStep.dt` 0 hung a window's catch-up loop; below 0, time stopped | engine-core `tests/fixed_step.rs` |
| A `SpriteFrame` on an entity that started inactive never got its region; a rewind wrote it, so the same tick hashed differently with and without a rollback | engine-core `tests/sprite_frames.rs` |
| A generation report holding non-ASCII text panicked when cut, after the paid call had run | engine-agent `starter::compact_tests` |
| Render scale 2 on a window over 4,096 pixels wide asked for an image past the texture limit, and wgpu panicked | engine-render `scale::tests` |
| Header lengths that added up to the body's length only by wrapping around passed the check, then slicing panicked | engine-save `tests/hostile.rs` |
| A slot whose file was gone but whose backup was good showed as damaged, and "continue" skipped it | engine-save `tests/save.rs` |
| The stream resampler held the last step of every packet instead of reaching the next packet's first sample: a click at every packet of a 44.1 kHz file on a 48 kHz device | engine-synth `stream::tests` |
| The spawners kit, driven by messages alone, stopped for good once the game destroyed its things: they stayed in its list | engine-cli `tests/kits.rs` |
| A cut from a default (`follow`) camera kept every `follow` number, so a cut to `top` was not a view from above | engine-cli `tests/kits.rs` |

## Decision

- `FixedStep` has a value check: finite, above 0, at most 1 s (`MAX_DT`).
- `resolve_frames` also resolves frames of off entities. The region is derived data, and an
  off entity is not drawn.
- `compact` cuts at a character boundary.
- `ScaleSettings::internal` lowers the scale for both sides alike so that neither passes
  `engine_assets::MAX_TEXTURE_SIDE` (8,192, the device's limit).
- `SaveFile::from_bytes` adds the lengths with checked sums.
- `SaveStore::info` shows the backup's header when the slot's file cannot be read, and keeps
  the reason in `problem`.
- The resampler makes only steps with both ends known. The step after a packet's last sample
  waits for the next packet.
- The spawner drops destroyed things from its list whenever the cap stops a spawn.
- A camera cut counts as "set by the scene" only the numbers that differ from the old mode's
  own.

## Results that change

- Scenes with a `SpriteFrame` on an off entity now hold its `SpriteRegion`.
- In the cameras kit's scene, the camera that cuts from `follow` to `orbit` now flies at the
  orbit numbers. Two rows of its pinned path and the five kit-cameras state hashes are pinned
  again.
- Streamed sound differs by less than one step at each packet edge.

The drift hash is unchanged.
