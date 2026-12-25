# 0815: Big-world joins: snapshot made off the tick, packed, sent in paced parts

Date: 2026-12-24. Status: accepted. Package NET-20 (`roadmap/network-3.md`). On decisions
0775, 0810 and 0813.

## Problem

A late joiner needs the whole world. Before this, the host wrote the snapshot (scene text
plus module bytes) on its own tick and sent it as one reliable message in the welcome.
Measured on the cloud (release): `nav-crowd-10k` is 4.88 MB and took 29 ms of the host's tick,
`planet-crowd` 3.43 MB and 124 ms: a 90 Hz tick is 11 ms, so every player stalled. One message
of megabytes also filled the reliable window, so the frames behind it waited, and the joiner
saw nothing until the very end.

## Decision

- The tick only copies state. `begin_snapshot` fixes the tick the joiner starts from (and holds
  the frames from it); the caller takes `Sim::capture_state` on that tick, which copies the
  scene's components and module bytes without writing text (17 ms for `nav-crowd-10k`, 1.6 ms
  for `planet-crowd`). Turning the copy into bytes and packing it happens on a worker thread in
  the host program (`snapshot-packer` in engine-cli, since sim crates may not start threads),
  which hands the bytes to `finish_snapshot`. A joiner keeps getting frames meanwhile and only
  starts once the snapshot arrives. `provide_snapshot` stays as the one-call form.
- Packed: `SYSNAPZ1`, the unpacked length (u64) and deflate at level 1 (`miniz_oxide`, already
  in the lock). Unpacking refuses more than 512 MiB and any length but the stated one, so a
  small hostile message cannot make a huge allocation. `nav-crowd-10k` packs to 2.56 MB in
  44 ms, `planet-crowd` to 0.43 MB in 129 ms, both off the tick. Plain snapshots still load.
- A snapshot over 16 KiB goes in parts of 4 KiB after the welcome, which then carries only
  the total length. Parts go at `LockstepConfig::snapshot_rate` (250,000 bytes a second by
  default) and only while the transport has less than two round trips of them waiting
  (`Transport::waiting`), after the frames of each flush: a link that cannot keep up slows the
  snapshot, never the frames. Each part names the welcome, its offset and the total; a part
  that does not fit is ignored. At most 64 MiB.
- The joiner reports `SessionEvent::JoinProgress { done, total }` every 64 KiB and at the end,
  so a game can show a bar.

## Measured

Test `crates/engine-net/tests/big_join.rs`, the drift scene plus 30,000 entities: 5.68 MB
raw, 0.80 MB packed; joined in 5.0 s over a 5 Mbit/s link both ways at 75 ms (+10 jitter) and
5% loss, progress at least every 0.63 s; the players already in stayed at most 6 ticks behind,
the same as without the join.

## Not done

The capture is still on the tick (17 ms for 10,000 agents). Copy-on-write module state would
take it under a millisecond; it waits for a measured need (NET-24's run).
