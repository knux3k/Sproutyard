---
name: sproutyard-multiplayer
description: Co-op lockstep with hash checks, rollback, lobbies, late join, Steam, achievements, cloud saves. Use when a task mentions multiplayer, co-op, netcode, rollback, lobby, desync, Steam, achievements or cloud saves.
---

# Co-op, Steam, achievements, cloud saves

Every peer runs the same deterministic sim; only input travels. The host stamps a tick's
input into a frame, clients run frames in order, state hashes are compared every
`hash_interval` ticks (decisions 0210 to 0213).

## Make the scene network-safe

1. Scripts read player `n`'s actions as `engine.action("p<n>.move_x")` and who is playing from
   the `NetPlayers` resource (`slots`). Never read the plain action names in co-op logic.
2. Prove it, no Steam or second machine needed:
   `sproutyard op net_simulate '{"scene":"scenes/main.scene.json","players":4,"late_join_at":200,"link":{"latency_ms":80,"loss":0.1}}'`.
   `all_equal` must be true. A non-empty `desyncs` gives the first tick where a peer differed:
   look for clock reads, unseeded randomness, hash map iteration or platform float maths
   before that tick. Which field: page `desync.md`.
3. Over real sockets, one process per peer (decision 0565):
   `sproutyard --json netplay host <scene> --wait-for 1 --addr-file host.addr --ticks 3600 --latency-ms 150 --loss 0.05`,
   then `sproutyard --json netplay join <scene> --host <address in host.addr>` with the same
   session flags. Equal `final_hash` in every report: in step.
   `--vanish-at <tick>` drops a client without a goodbye.
4. Always-on host with no player: `serve.md`.
5. Add a stability mode for the scene like any other.

## Wire it in the game's Rust code

- Engine: add `engine_net::NetModule` (`Engine::builder().module(...)`).
- Transport: `Endpoint::new(UdpDatagram::bind(addr))` for LAN, `engine_net::LoopbackNet` for tests and
  local split screen, Steam (below), or a join code through a relay, no store: `join-code.md`. All implement `engine_net::Transport`. Wrap a socket in
  `engine_net::Conditioned::new(socket, link, seed)` (call `set_now` each poll) to test over a bad network.
- Lobbies: the `engine_net::Lobbies` trait (`engine_net::LocalLobbies` in process, `engine_steam::SteamLobbies`). The lobby owner is the
  host; members become clients.
- Each fixed step. Host: `poll`, `set_local`, `next_frame`, `apply_frame` then `Sim::step`,
  `record_hash` when `should_hash`, `provide_snapshot` when `needs_snapshot`, `flush`.
  Client: `poll`, `set_local`, run `frames_due` frames the same way, `flush`; on
  `SessionEvent::Welcomed` with a snapshot, `restore_snapshot` first.
- Lockstep input takes a round trip: move the local avatar outside the sim, or use rollback.

## Fast action: rollback

Each press runs on the next tick, others' input is guessed and corrected: `rollback.md`.

## Host-owned worlds (hosted sessions)

Host runs the world and streams it: `engine_net::HostedHost` and `engine_net::HostedGuest`, not
lockstep (0214). Poll transport then session each frame; game messages off channel 255; `engine_net::Endpoint::set_max_message` caps size.
LAN: `engine_net::LanBeacon` (host), `engine_net::LanBrowser` (join page).

## Watching and replays (decision 0573)

- A watcher is `Client::watching(cfg, host)`: no slot, no input, welcomed with a snapshot, its
  hashes checked (a mismatch reports slot 255). `net_simulate` with `"watchers": 1, "watch_join_at": 600`.
- A run is kept as a replay file: `replay_record` writes it, `replay_play` or
  `<game> --replay <file> [--headless]` plays it and says whether the hash came back.
  `"snapshot_every": 3600` keeps snapshots beside it; `replay_seek` `{path, tick}` starts there.
- A race ghost is the component `GhostTrack` (`mode` record or play, `file`, `ticks`, `frame` 0):
  `ghost_save` writes the track a recording entity kept, `ghost_check` reads one.

## Pages

- `desync.md`: desync reports (the first tick, component and field two peers differ in).
- `platform.md`: achievements, stats, leaderboards, cloud saves and Steam setup.
- `serve.md`: the dedicated server, its package target.
- `rollback.md`: rollback sessions and the duel example.
- `migration.md`: the host leaves (the lowest slot takes over), a dropped player rejoins.
