---
name: marionette-multiplayer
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
   `marionette op net_simulate '{"scene":"scenes/main.scene.json","players":4,"late_join_at":200,"link":{"latency_ms":80,"loss":0.1}}'`.
   `all_equal` must be true. A non-empty `desyncs` gives the first tick where a peer differed:
   look for clock reads, unseeded randomness, hash map iteration or float maths that differ
   between machines in what ran before that tick (the determinism rules in the engine docs).
3. Add a stability mode for the scene like any other.

## Wire it in the game's Rust code

- Engine: add `marionette_net::NetModule` (`Engine::builder().module(...)`).
- Transport: `Endpoint::new(UdpDatagram::bind(addr))` for LAN, `marionette_net::LoopbackNet` for tests and
  local split screen, or Steam (below). All implement `marionette_net::Transport`.
- Lobbies: the `marionette_net::Lobbies` trait (`marionette_net::LocalLobbies` in process, `marionette_steam::SteamLobbies`). The lobby owner is the
  host; members become clients.
- Each fixed step. Host: `poll`, `set_local`, `next_frame`, `apply_frame` then `Sim::step`,
  `record_hash` when `should_hash`, `provide_snapshot` when `needs_snapshot`, `flush`.
  Client: `poll`, `set_local`, run `frames_due` frames the same way, `flush`; on
  `SessionEvent::Welcomed` with a snapshot, `restore_snapshot` first.
- The local player's own avatar and camera should move outside the sim at once and follow the
  sim's result (client input takes a round trip).

## Host-owned worlds (hosted sessions)

Host runs the world and streams it: `marionette_net::HostedHost` and `marionette_net::HostedGuest`, not
lockstep (0214). Protocol text changes with the wire format; poll transport then session each
frame; game messages off channel 255; `marionette_net::Endpoint::set_max_message` caps size.
LAN: `marionette_net::LanBeacon` (host), `marionette_net::LanBrowser` (join page).

## Pages

- `platform.md`: achievements, stats, leaderboards, cloud saves and Steam setup.
