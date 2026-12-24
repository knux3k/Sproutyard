# Dedicated server (decision 0572)

`sproutyard serve server.json` hosts a co-op lockstep session with no player and no window:

```json
{"scene": "scenes/main.scene.json", "bind": "0.0.0.0:27015", "players": 2}
```

- `players`: how many to wait for before tick 0 (later ones join by snapshot), at most 8. The
  server holds no slot (decision 0811): players take slots 0 to 7, a ninth is refused as full,
  and if the server falls silent the lowest player takes over as a host that plays. Other keys:
  `max_ticks`, `seed`, `tick_us`, `hash_interval`, `timeout_s`, `actions`, `status_every_s`
  (default 10), a desync folder, and `simulate_link` (tests only: a bad network on the server's
  socket). Unknown keys are refused. `net_simulate` with `host_plays: false` runs the same
  session in one process.
- It prints one JSON status line every `status_every_s` seconds (tick, players, heap bytes,
  traffic, desyncs). Ctrl-C or SIGTERM stops it; it then prints its report and exits 0.
- Players join with `netplay join <scene> --host <address>`, or a game's own client code.
- `sproutyard package <game> --target server-linux-x64` makes `<game>-server` plus a
  `server.json`; started with no arguments it serves that file. It has no gamepad code and opens no
  window, GPU, sound or headset device (audio and xr are linked only so scenes with those
  components load). `--target all` leaves it out.
- A config with `relay` is refused: the server cannot register with a relay yet (players
  can, `join-code.md`).
