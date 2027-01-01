# Dedicated server (decision 0572)

`sproutyard serve server.json` hosts a co-op lockstep session with no player and no window:

```json
{"scene": "scenes/main.scene.json", "bind": "0.0.0.0:27015", "players": 2}
```

- `players`: how many to wait for before tick 0 (later ones join by snapshot), at most 8. The
  server holds no slot (decision 0811): players take slots 0 to 7, a ninth is refused as full,
  and if the server falls silent the lowest player takes over as a host that plays. Other keys:
  `max_ticks`, `seed`, `tick_us`, `hash_interval`, `timeout_s`, `actions`, `status_every_s`
  (default 10), a desync folder, `streams` (below), and `simulate_link` (tests only: a bad
  network on the server's socket). Unknown keys are refused. `net_simulate` with `host_plays: false` runs the same
  session in one process.
- It prints one JSON status line every `status_every_s` seconds (tick, players, heap bytes,
  traffic, desyncs). Ctrl-C or SIGTERM stops it; it then prints its report and exits 0.
- Players join with `netplay join <scene> --host <address>`, or a game's own client code.
- `sproutyard package <game> --target server-linux-x64` makes `<game>-server` plus a
  `server.json`; started with no arguments it serves that file. It has no gamepad code and opens no
  window, GPU, sound or headset device (audio and xr are linked only so scenes with those
  components load). `--target all` leaves it out.
- `"relay": "relay.example.com:3478"`: players join by the code the server prints
  (`{"status": "room", "code": ...}`), not by address: `join-code.md`.

## Streamed values (decision 0812)

Hands, heads and triggers change every tick; only their newest value counts. List them as
`streams` in the session settings (and `server.json` for a server), the same
on every peer: `{"name": "xr.left_grip", "kind": "pose", "range_m": 2.0}` (the seven actions
`.px` to `.qw`, positions in 1/8192 m within the range, rotations smallest three) or
`{"name": "grip_l", "kind": "amount"}` (0 to 1 in 1/255). The sender rounds, and every peer
reads the same bits. Their actions stay out of `actions`. `net_simulate` and `netplay` take
`streams` / `--streams` as a test input: 8 players with two poses and two grips at 60 ticks a
second use about 37 kbit/s up and 310 kbit/s down each over 150 ms with 5% loss.

## Joining a big world (decision 0815)

A late joiner's snapshot is copied on the tick and packed off it: when `needs_snapshot`, call
`begin_snapshot` (the tick it starts from), take `Sim::capture_state`, pack it on a worker
(`pack_snapshot`) and hand the bytes to `finish_snapshot`. `netplay` and `serve` do this.
Over 16 KiB it goes in paced parts after the frames (`snapshot_rate`, default 250,000 bytes
a second); the joiner sees `JoinProgress { done, total }` events for a bar. `net_simulate`
takes `rate_kbit` and `snapshot_rate` and reports `join_seconds` and `snapshot_bytes`.

## Keeping the world (decision 0814)

`"save_dir": "saves/server"` in `server.json` saves the world every 300 s
(`"save_every_s": 300`) and on a clean stop, into the slot `"save_slot": "world"`;
`"load": "world"` starts from it. A loaded
world has no players: each joins by snapshot. Single player opens the same file with
`engine_save::load` and then `engine_net::sim::forget_players`. `netplay host --load <slot>`
does the same for a hosted session.

## Game speed and slow players (decision 0819)

The host's ticks follow `TimeControl` (pause, 0.05 to 8 times); in your own loop ask `engine_net::HostPace`:
`turn`, then a tick while `due`, then `stepped`. A player `behind_ticks` (45) late raises
`SessionEvent::Behind`, then `SessionEvent::Caught`; one `max_lag_ticks` (1,800) late is dropped. `Host::lag`
has the numbers; clients call `note_tick` with each tick's cost. `net_simulate` takes `slow_slot`.
