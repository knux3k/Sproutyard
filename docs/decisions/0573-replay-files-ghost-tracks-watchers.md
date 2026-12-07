# 0573: Replay files, ghost tracks and watching peers

Date: 2026-12-07. Status: accepted (package NET-6). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics: not touched).

## Context

Input recordings already reproduce a run exactly in a headless world. NET-6 asks for three
things on top: a file a player or maker can keep and play from the shipped game, a race ghost,
and a lockstep peer that only watches. SHP-2 (crash folders) had landed, but its folder is a
snapshot plus the inputs since it, made for one purpose; a replay starts at tick 0.

## Decision

**Replay file.** One JSON file, format `sproutyard.replay` version 1 (`crates/engine-agent/src/
replay.rs`): engine version, a content id, scene, seed, ticks, the input events and the final
`state_hash`. The content id is `scene:<sha256 of the scene file>` or `package:<sha256 of
game.package.json>`; a mismatch is a note beside the verdict, not a refusal, because the hash
is the real check. Limits: 16 MiB, 400,000 events, events checked like any input file.
Operations `replay_record` (runs a scene, optionally with an input file, and writes the file)
and `replay_play` (plays it headless and returns `verified`). The packaged binary plays one:
`<game> --replay <file>` in a window (the events go in as an input file for exactly the
recorded ticks) or with `--headless` one JSON line and exit code 1 on a mismatch. It reuses
`verify_file`, the same code as the operation. No new format for crash folders: SHP-2's folder
stays what it is.

**Ghost track.** A new optional core component `GhostTrack { mode, file, ticks, frame }`
(`crates/engine-core/src/ghost.rs`, one new component beside every existing one). `record`
keeps the entity's `Position` (else `Transform` translation) in millimetres and its rotation in
16-bit steps, one frame per tick, in a memory-only resource, at most 216,000 frames and 64
recorders. `ghost_save` writes a bounded binary track (`SGHOST01`, count, 20 bytes a frame);
`ghost_check` reads one. `play` reads the file once into the system's own cache and sets the
placement each tick, so playback is simulation state and hashes the same everywhere. The
progress counter `frame` is in the component, so a snapshot restore rewinds it, and a restore
that goes back overwrites the frames after it. A missing or damaged file is one
`ghost_failed` event with code `ghost.file`; the end of a track is one `ghost_done` event and
the entity stays on the last frame. A world without a `GhostTrack` runs two empty queries.

**Watching peer.** `Client::watching` sends a hello with one extra byte. The host welcomes it
with a snapshot like a late joiner, but gives it no slot and no roster entry, ignores its input
batches, streams it every frame and compares its hashes like a player's (a mismatch is
`Desync` with slot 255, `WATCHER_SLOT`). At most 32 watchers per host. The simulation cannot
tell a watcher is there. `net_simulate` takes `watchers` and `watch_join_at`.

## Why

- A hash at the end is the whole proof of a replay, so the file stays small and the check is
  one number; everything else is explanation.
- The ghost reuses what makes the engine reproducible (the tick, a file read once) instead of
  a second clock: nothing differs per machine.
- A watcher as a flag on the existing client keeps one protocol and one frame stream. Frames
  already hold everything, so a watcher costs the host one stream and one snapshot.

## Focuses

Modularity: three optional parts, each one new file, none changes an existing component or a
pinned hash. Context: three operations, two with small bounded answers. Performance: replay
and ghost cost nothing when unused; a recording tick is one append (the stability mode
`ghost-lap` measured p99 0.034 ms in a release build over 216,000 ticks).

## Rejected

- Recording the track inside the scene state: it would put 4 MB into every snapshot and hash.
- Writing files from a system: the tick stays free of disk work; `ghost_save` and the game's
  own save step do the write.
- A separate watcher protocol or a read-only lobby role: more states for the same stream.

## Not done yet

Playing a replay in a window has not run in a real window (a person at a screen, OWN-4); a watcher over
real UDP is one more peer type for NET-1's real-socket proof; seeking inside a long replay is
NET-10.
