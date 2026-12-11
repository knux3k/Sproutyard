---
name: sproutyard-multiplayer
description: Co-op lockstep with hash checks, lobbies, late join, Steam, achievements, cloud saves. Use when a task mentions multiplayer, co-op, netcode, lobby, desync, Steam, achievements or cloud saves.
---

# Co-op, Steam, achievements, cloud saves

Every peer runs the same deterministic sim; only input travels. The host stamps each tick's
input into a frame, clients run frames in order, state hashes are compared every
`hash_interval` ticks (decisions 0210 to 0213).

## Make the scene network-safe

1. Scripts read player `n`'s actions as `engine.action("p<n>.move_x")` and who is playing from
   the `NetPlayers` resource (`slots`). Never read the plain action names in co-op logic.
2. Prove it, no Steam or second machine needed:
   `sproutyard op net_simulate '{"scene":"scenes/main.scene.json","players":4,"late_join_at":200,"link":{"latency_ms":80,"loss":0.1}}'`.
   `all_equal` must be true. A non-empty `desyncs` gives the first tick where a peer differed:
   look for clock reads, unseeded randomness, hash map iteration or float maths that differ
   between machines in what ran before that tick (the determinism rules in the engine docs).
   Which field: page `desync.md`.
3. Over real sockets, one process per peer (decision 0565):
   `sproutyard --json netplay host <scene> --wait-for 1 --addr-file host.addr --ticks 3600 --latency-ms 150 --loss 0.05`,
   then `sproutyard --json netplay join <scene> --host <address in host.addr>` with the same
   session flags. Equal `final_hash` in every report means the copies stayed in step;
   `--vanish-at <tick>` drops a client without a goodbye.
4. A host with no player of its own (decision 0572): `sproutyard serve server.json`, config
   `{"scene": ..., "bind": "0.0.0.0:27015", "players": 2}`; Ctrl-C or SIGTERM stops it, one JSON
   status line a few seconds. `sproutyard package <game> --target server-linux-x64` makes a
   package with no audio or gamepad that serves its own `server.json`. No relay yet (NET-4).
5. Add a stability mode for the scene like any other.

## Wire it in the game's Rust code

- Engine: add `engine_net::NetModule` (`Engine::builder().module(...)`).
- Transport: `Endpoint::new(UdpDatagram::bind(addr))` for LAN, `engine_net::LoopbackNet` for tests and
  local split screen, or Steam (below). All implement `engine_net::Transport`. Wrap a socket in
  `engine_net::Conditioned::new(socket, link, seed)` (call `set_now` each poll) to test over a bad network.
- Lobbies: the `engine_net::Lobbies` trait (`engine_net::LocalLobbies` in process, `engine_steam::SteamLobbies`). The lobby owner is the
  host; members become clients.
- Each fixed step. Host: `poll`, `set_local`, `next_frame`, `apply_frame` then `Sim::step`,
  `record_hash` when `should_hash`, `provide_snapshot` when `needs_snapshot`, `flush`.
  Client: `poll`, `set_local`, run `frames_due` frames the same way, `flush`; on
  `SessionEvent::Welcomed` with a snapshot, `restore_snapshot` first.
- The local player's own avatar and camera should move outside the sim at once and follow the
  sim's result (client input takes a round trip).

## Host-owned worlds (hosted sessions)

Host runs the world and streams it: `engine_net::HostedHost` and `engine_net::HostedGuest`, not
lockstep (0214). Protocol text changes with the wire format; poll transport then session each
frame; game messages off channel 255; `engine_net::Endpoint::set_max_message` caps size.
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
- `migration.md`: the host leaves (the lowest slot takes over), a dropped player rejoins its slot.
