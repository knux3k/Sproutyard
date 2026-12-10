# 0578: Long replays with snapshots, and a report on demand

Date: 2026-12-09. Status: accepted (package NET-10). Focuses 1 (modularity), 2 (limited
context), 3 (performance), 4 (graphics: not touched).

## Context

A replay file (decision 0573) plays a run from tick 0: reaching tick 200,000 of an hour-long
session means simulating all of them. A crash folder (decision 0612) holds the last rolling
snapshot and the inputs since it, but is written only when the game stops. A bug that is not a
crash (a stuck door, a wrong total) left nothing behind.

## Decision

**Snapshots beside a replay.** `replay_record` takes `snapshot_every` (ticks; none by
default, so recordings stay what they were). Every that many ticks it writes the world as a
save file (`engine_save`'s format, the one crash folders and slots use) into a folder beside
the replay: `lap.replay.json` gets `lap.replay.snapshots/`, with `index.json` (format
`sproutyard.replay_snapshots`, version 1: the replay's final hash, and per snapshot its tick,
file, size and `state_hash`) and one `t<tick, 12 digits>.msave` per snapshot. The replay file
itself does not change: an engine without this package still reads it.

Bounds: `snapshot_max` files (default 64, at most 1,024) and `snapshot_bytes` in all (default
64 MiB, at most 1 GiB). Past either, the oldest are thinned first, like a binary counter: the
oldest snapshot whose gap to the one before equals the gap after it, and whose own older gap
is at least twice as wide, goes, so two equal gaps become one twice as wide (with no such
snapshot the oldest goes; never the newest). The gaps never shrink towards the start, so the
whole run stays covered and its end, where a person seeking usually wants to be, densely.

**Seeking.** `replay_seek {path, tick}` loads the scene, restores the newest snapshot at or
before `tick` (tick 0 when there is none), checks the restored world's hash against the index
and falls back to an older snapshot, then to the start, when it differs, and steps to `tick`.
It answers the hash at `tick`, the snapshot used, the ticks stepped and the wall time. Stepping
back is seeking to an earlier tick. With `keep`, the world is kept as a live session to
inspect or step on. A snapshot restored with module state missing (`exact` false) is refused
as a start point: a seek that is not exact is not a replay.

**Report on demand.** A report is a crash folder whose `kind` is `report`: the newest rolling
snapshot, the inputs since, versions, the pack set and the settings, and the `state_hash` at
the tick it was taken (`last_tick`), in `crashes/report-<time>-<n>/` (newest 5 kept, apart
from the crash folders' own 5). The note is kept in `error`. `crash.json` stays version 1
with optional fields (`state_hash`, `settings`, and `info.packs`), so older readers still read
it. `crash_replay` opens both: for a report it runs to exactly `last_tick` and `reproduced`
means the hash came back. A folder with no inputs is restored without feeding an empty list,
which would add input state and change the hash.

Three ways to take one:

- A script calls `engine.reportProblem(note)`. That raises `serial` of the new resource
  `ReportRequest { serial, note }`; the packaged game's window sees the number change after
  the tick and writes the folder. The host never writes into the world, so the call replays
  like any other and the resource is opt-in (absent until a script asks).
- The `menus` kit makes the same call from a button with action `menu.report` after a
  confirm dialog (menu entry). No shipped screen has the button, so every kit scene and
  starter hashes and draws as before; a game adds it to its pause screen.
- The operation `report_capture {session, note}` writes the same folder from a live session
  (snapshot taken now, no inputs needed), under the project's `reports/` folder.

The pack set is the names (not paths) of the folders laid over the game folder (decision
0563), empty until SHP-7 lays any. The settings are copies of the player's `settings.json`
and `input-bindings.json` (at most 64 KiB each, scrubbed like everything else).

## Why

- Snapshots are save files because restoring a save is already exact and checked; a second
  format would need its own proof.
- A folder beside the replay keeps the replay small and shareable on its own; the snapshots
  are a cache that can be thrown away and made again by recording.
- Thinning like a binary counter keeps the bound fixed while still covering the whole run.
- A report as a crash folder means one reader (`crash_replay`), one scrubber, one bound.

## Focuses

Modularity: opt-in parameters, one new resource, no changed component or pinned hash.
Context: two operations with small answers; the full tool listing's limits go up by
about 3.3 KB for them, to 440,500 and lean 229,500 bytes (440,194 and 229,216 with every
feature on main after the weather, project upgrade, crowd and desync operations the fourth template, blasts and profiles, after cutting field notes). Performance: a recording without
`snapshot_every` costs nothing more; seeking costs one restore plus the ticks after the
snapshot (measured in the package's proof). Graphics: not touched.
