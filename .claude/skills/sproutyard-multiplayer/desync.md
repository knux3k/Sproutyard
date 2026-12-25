# Desync reports (decision 0575)

A failed hash check says two peers differ at a hash tick. A report says where: the first tick
whose state differs, the component types that differ there and the module that owns them, and
the entity, component and field differences at the failed tick.

## In one process

`sproutyard op net_simulate '{"scene":"scenes/main.scene.json","desync_reports":true}'`: on
each peer's first desync, the answer's `"desync_reports"` list compares the host's state with
the peer's.
`"desync_dir":"desyncs"` also writes the bundles there (not on a read-only server).
Every peer of `net_simulate` runs the same build, so a report there means something in the
scene is not a function of the inputs (a clock, unseeded randomness, an address, a thread).

## Over real sockets

Give every peer `--desync-dir desyncs` (`sproutyard netplay host|join`). On a desync the host
writes its bundle, and a client writes its own when the host tells it (a `DESYNC` message).
Bring the files together, then:
`sproutyard op desync_compare '{"a":"desyncs/<host folder>/slot-0.desync","b":"<client file>"}'`.

## Reading a report

- `first_tick` and `first_types`: where to look. `last_equal_tick` is the tick before it.
  `<clock>` is the random generator; `module:<name>` a module's own saved state.
- `differences`: entity, component, field, both values, at `tick` (the failed check), the
  first types first. `owners` names the module of each type (`core`: built-in).
- `same_start` false: the peers already differed at the checkpoint (different scene, seed or
  build). `same_inputs` false: the session ran different frames, a networking bug.
- `replayed_same` false for a peer: re-running its own frames gave a different state, so the
  difference on that peer is not reproducible (time, threads, memory addresses).

## World cells and ground in shared play

Every machine loads the cells, and the ground tiles under them, round every `StreamAnchor`
(decision 0890), so a dig over a tile that is not loaded is refused the same everywhere.
1. Anchor only simulated entities every machine moves the same way: a player's body, or a
   focus entity a player's actions move. Never a camera: the first frame refuses one
   (`cells.local_anchor`); a game on one machine may keep it.
2. Treat a refused far dig (`terrain.tile_unloaded`) as a normal outcome, such as "too far".
3. Keep a player's reach inside the anchor's radius; after a jump, digs are refused until
   the tiles load (`lead` ticks, two tiles a tick).

## In a game's own loop

`engine_net::DesyncRecorder::new(desync::DEFAULT_KEEP)`: `start` where the session starts,
`frame` with each frame run, `checkpoint` at each hash tick; on `SessionEvent::Desync` (host)
or `SessionEvent::Desynced` (client) call `bundle` and write `encode()` to a file;
`engine_agent::netplay::write_bundles` keeps the newest 8 folders. It costs one snapshot per
hash tick, so turn it on for test builds and play tests.

## Limits

A recorder keeps 4 checkpoints (4 hash intervals for the news to come back); a bundle is at
most 64 MiB (`MAX_BUNDLE`), and a reader refuses more or another format version.
