# Host migration and rejoining (decisions 0576, 0577)

Both are off by default. Turn them on in `engine_net::LockstepConfig`:
`host_migration: true`, `rejoin_grace_us: 30_000_000` (30 s).

## The host leaves

1. Every client keeps the roster and its last 600 frames. When the host is silent for
   `timeout_us`, the player with the lowest slot left gets `SessionEvent::Promoted`; the
   others get `SessionEvent::HostMigrated { slot, peer }` and need do nothing.
2. On `SessionEvent::Promoted`, swap the client for a host and keep the same sim and transport:
   `let host = client.into_host(now)` (nothing only for a watcher). From then on
   run the host's step: `poll`, `set_local`, `next_frame`, `apply_frame`, `Sim::step`,
   `provide_snapshot` when `needs_snapshot`, `flush`.
3. The new host first hands out the old host's frames it had not run, unchanged, then its own,
   the first saying the old host left. Its slot stays its own: `host.local_slot()`.
4. A player behind it gets the frames it lacks. A player that ran old-host frames the new host
   never got is sent `SessionEvent::Welcomed` with a snapshot: restore it as for a late join.
5. Held actions are sent again in full after the switch. A quick press and release the old
   host never stamped is lost.
6. Watchers say hello to the new host and are welcomed with a snapshot.
7. The lobby: the new host takes it with `Lobbies::set_owner` where the backend has it.

## A player drops and comes back

- The host keeps a dropped slot for `rejoin_grace_us`; late joiners get other slots.
- Back from the same address: `Client::new(cfg, host)` is enough. From a new address or a new
  run of the game: keep `client.rejoin_token()` with the session's address and come back with
  `Client::rejoin(cfg, host, token)`. The host sends `SessionEvent::Rejoined { slot, peer }`
  and a snapshot; the player has the same slot, so scripts see the same `p<n>` actions.
- After the grace time it is a plain late join into a free slot.
- The token is not a password: lockstep checks nobody.

## Prove it

`net_simulate` with `"players": 4, "host_drop_at": 300`: `all_equal` true and `migrations`
lists the new host's slot and tick. With `"drop_slot": 1, "drop_at": 100, "rejoin_at": 400`:
`rejoined_slot` is 1. `rejoin_grace_ms` sets the kept time.

## Everyone goes back (decision 0819)

Load the save on the host's sim, call `engine_net::resume_session`, give the snapshot as for a
late join, then go on. Each player gets `SessionEvent::Welcomed` with it and keeps its slot.
`engine_net::SessionRecording` (call `start` at every welcome, `frame` for each frame) replays it all.
`net_simulate` with `"go_back_at": 600, "go_back_to": 200`: `recordings_equal` is true.
