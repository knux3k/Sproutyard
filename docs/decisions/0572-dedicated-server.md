# 0572: A dedicated server is the lockstep host with no player, a lean build and a config file

Status: accepted

## Problem

Co-op games host from a player's machine. A game that wants an always-on host (a friends'
server, a test rig, a cloud box without a GPU) had to start the full game, with its window,
audio and gamepad code, and a local player. NET-5 asks for a package target without those and
a `serve` command: config file, bounded logs, clean stop on a signal, a JSON status line.

## Decision

- `sproutyard serve <config.json>` runs the loop of `netplay host` (decision 0565) as a server:
  `netplay::HostRun.serve` switches off the random local input, the gather time-out and the
  tick limit, adds a stop flag and a status callback. One loop serves both commands, so the
  soak test and the server cannot drift apart. The server keeps slot 0 (the lockstep host
  holds a slot), so a session has at most 7 other players; its entity in the scene never gets
  input.
- Config keys: `scene`, `bind` (default `0.0.0.0:27015`), `players` (to wait for before tick 0,
  default 1), `max_ticks`, `seed`, `tick_us`, `hash_interval`, `timeout_s`, `actions`,
  `status_every_s` (default 10, at least 1 when not 0), `desync_dir`, `relay`. Unknown keys and
  any `relay` are refused: connecting through a relay waits for NET-4 and a silent ignore would
  be worse than an error.
- Bounds: one status line per interval on stdout, kept nowhere; the report's event list is
  capped as in 0565; no log file; desync bundles keep the newest 8.
- Stop: `ctrlc` (feature `termination`: SIGINT, SIGTERM, SIGHUP, Ctrl-C on Windows) sets one
  static `AtomicBool`; the loop reads it once per wake-up and returns its report. The crate is
  the safe way to do this without `unsafe` in our code; it is added to `netplay`.
- Package target `server-linux-x64` (`Target.server`): the engine binary built with `netplay`
  plus of the game's features all but `gamepad` (`save`, `physics`, `audio`, `anim`, `ui3d`,
  `script`, `jobs-ts`, `xr`): CI showed that a scene with `AudioSource` or `XrRig` does not load
  without the feature that registers it, so those stay linked; no device, window or headset
  is ever opened. Named `<game>-server`; `server.json`
  beside it (the game's own, else its entry scene on port 27015 for one player); started with no
  arguments it serves that file. `all` leaves it out. A game with its own Rust binary is refused.
  Its smoke run steps the entry scene headless, then serves 30 ticks and leaves.
- The renderer crate is still linked (the engine's CLI depends on it unconditionally) but is
  never started: no window, no GPU device. Making it optional is a larger change, left open.

## Alternatives

- A second binary crate for the server: smaller, but a second command line to keep in step with
  the CLI and its docs. Rejected for now; the size is recorded in the roadmap proof.
- Hosted star topology (`HostedHost`): a different design for server-authoritative games
  (NET-3); this server hosts the existing lockstep sessions, which every co-op example uses.
