# 0812: Streamed values and poses with stated rounding

Date: 2026-12-24. Status: accepted. Package NET-18 (`roadmap/network-3.md`). On decisions
0210, 0775, 0810 and 0811.

## Problem

Decision 0810 measured that a value which changes on every tick, such as a hand pose, goes as
an action change in an input batch that is repeated until it is acknowledged, and again in
every frame. Eight players with 16 changing values made 900-byte frames and 98-byte batches,
and the clients fell 2,414 ticks behind. Pose values were raw `f32` from each runtime, so
nothing stated their rounding.

## Decision

- `LockstepConfig::streams`: a list of `StreamSpec` (name and kind), the same on every peer,
  at most 32 (`stream::MAX_STREAMS`). Written flat in settings:
  `{"name": "xr.left_grip", "kind": "pose", "range_m": 2.0}` or
  `{"name": "grip_l", "kind": "amount"}`. Stream actions are not in `actions`.
- Kinds and their rounding, done once by the sender (`StreamSpec::round`):
  - `pose`: seven actions `<name>.px` ... `<name>.qw`. Position in steps of 1/8192 m
    (`i16`), clamped to `range_m` (above 0, at most 4 m) around the origin. Rotation as the
    three smallest components of the normalised quaternion in steps of 1/46340 (`i16`, about
    1/32767 of 1/sqrt(2)) and the index of the largest, whose sign is made positive. 13 bytes.
  - `amount`: one action, 0 to 1 in steps of 1/255 (`u8`). 1 byte.
  NaN and infinities read as 0. The range form of amounts in the plan (65,535 steps) is left
  out until a game needs it.
- Every peer decodes the same integers with the same operations (`StreamValue::decoded`): an
  integer to float, a division by a power of two or a constant, and one square root for the
  largest component, in a fixed order. Rust forms no fused multiply-add on its own, so the
  bits are the same on every machine; a test pins them.
- A client sends the newest rounded value of each stream in every `INPUTS` packet, after the
  input batches, with the packet's number; it never repeats an old one. The host keeps the
  newest per player (an older packet that arrives late changes nothing, a value of another
  kind than the settings say is dropped) and stamps a stream into a frame only when it
  differs from the last one stamped for that slot: frames carry (slot, stream, value). The
  host's own player does the same. A `Leave` clears what was stamped for the slot, and the sim
  sets the stream actions of a player who leaves to 0, like its other actions.
- Buttons and other actions keep the batches of 0775: a press and a release are never merged.
- The protocol has a version byte now (`SESSION_VERSION` 2), at the end of every `HELLO`. A
  peer without it is refused with `OTHER_VERSION`; a damaged hello from a player already in the
  session is ignored. Desync bundles go to format 2 (frames carry streams).
- `net_simulate` takes `streams: true` and `netplay` takes `--streams`: two hand poses and two
  grips that move on every tick, `hand_l.px` carrying the sample time so the report states
  how old a stamped value was (`stream_age_ms`) and the largest datagram
  (`largest_datagram`). `serve` reads `streams` from `server.json`.

## Measured

Cloud container, debug build, `drift.scene.json`, 8 players beside a host that does not play,
60 ticks a second, 3,600 ticks, 75 to 95 ms each way, 5% loss, 1% duplicates
(`crates/engine-net/tests/streams.rs`): equal hashes; every player 36 to 37 kbit/s up and
305 to 307 kbit/s down (targets 64 and 512); a stream value at most 101 ms old when stamped
(one way plus a tick; the bound is a round trip plus two ticks); largest datagram 888 bytes;
players at most 8 ticks behind, 33 after a frame lost three times. Over real sockets the
9-process `serve` run of NET-17 now streams too, with equal hashes.

## Not done

- A headset's poses reach a session as the `xr.<source>` actions a game names as streams;
  sampling them once per tick at the tick's display time is the game loop's (NET-21).
- Two machines on real routers (OWN-6).
