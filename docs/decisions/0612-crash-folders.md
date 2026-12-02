# 0612: Crash folders that replay

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance).

## Context

A shipped game that crashed kept nothing: the panic hook lived only in the stability suite,
and a packaged run wrote no log (roadmap SHP-2). The simulation is deterministic and all
input enters it as queued events, so the last snapshot plus the inputs queued since it make
a crash repeatable from a small folder.

## Decision

- Player data stays under the per-user game folder the saves already use
  (`%APPDATA%\<game>` on Windows, `$XDG_DATA_HOME/<game>` elsewhere): `saves/`, `logs/` and
  `crashes/`, each bounded. Nothing is written beside the executable.
- `marionette_agent::crash::CrashKeeper` runs beside a packaged game's window. Every 600
  ticks (10 s at 60 Hz) it copies the state on the tick's thread and hands it to the save
  crate's background writer (`crashes/rolling/snapshot.msave`, the save format, so a crash
  folder is also a save folder that `state_diff` and `state_hashes` read). Since that
  snapshot it keeps every input the window queued, as it went to the simulation (at most
  50,000; more marks the folder as not replayable), and the last 200 log lines. Not the
  input module's own recording: the inputs of the frame that crashed reach that recording
  only inside the tick that panicked. An input queued before the snapshot was taken but for
  its tick may be fed twice on replay; feeding the same value again changes nothing. A load
  that moves the tick back clears the inputs and takes a new snapshot at once.
- On a panic (the hook keeps the message and place; the window run is caught with
  `catch_unwind`) or a fatal error returned by the window: write `crashes/crash-<time>-<n>/`
  with `crash.json` (format `marionette.crash` v1: kind, error, place, last tick seen, engine
  and game versions, a SHA-256 of `game.package.json` as the content hash, platform, GPU
  name, entry scene), `snapshot.msave`, `inputs.json` (the events file format) and
  `log.txt`. Keep the newest five folders. The existing error box names the folder.
- The panic hook only notes the panic; the folder is written after the unwind, on the main
  thread. A panic caught inside the engine (a script callback, an operation) writes nothing.
- Every text that goes into a folder or the log passes `marionette_host::scrub`: the home
  folder, user name, machine name, the game and data folders, and any other absolute path
  (kept as `.../<last two parts>`) are removed. A test checks a folder holds none of them.
- `marionette_host::RollingLog`: `logs/marionette.log`, renamed to `marionette.1.log` at
  1 MiB, so at most 2 MiB. Lines: start (versions, platform, GPU), problems the window run
  collects (sound, controllers, saves), engine events whose kind ends in `_error` or
  `_failed`, the end of the run or the crash.
- `crash_replay` (operation) and `marionette replay <folder>`: load the entry scene, restore
  the snapshot, feed the inputs headless, step with `catch_unwind` until a panic or 64 ticks
  past the last tick seen. Output: whether the same error came back, the tick it came at
  (the tick being stepped), the error, the last engine events, and the hash when no panic
  came. The crash tick is found by the replay, not stored: the hook cannot read the world.

## Consequences

- A crash costs the player nothing extra; the running game pays one state copy every
  10 seconds (the cost of an autosave copy) and a vector push per queued input.
- A crash folder is only exact for the same build and content: `crash_replay` reports the
  engine and content of the folder, and a different build may not reproduce the panic.
- A game that switched scenes with `SceneChange` into another folder replays with the entry
  scene's folder as the base for relative paths: such a crash may not replay. Not handled.
- A fatal error that is not a panic (GPU, window) is written with kind `error`; replay
  reaches the tick but reports `reproduced: false`, since the simulation did not cause it.
- A VR game playing in the headset (decision 0190) runs its own loop and keeps no crash
  folder yet; in a window it does.
- Proof: `crates/marionette-agent/tests/crash_replay.rs` (same panic at the same tick, a
  folder made on Linux replayed on every CI platform, no names or absolute paths, bounds
  after 1,000 runs) and the host crate's `report` unit tests.
