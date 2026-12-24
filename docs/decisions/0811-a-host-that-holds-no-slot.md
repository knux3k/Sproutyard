# 0811: A host that holds no slot

Date: 2026-12-24. Status: accepted. Package NET-17 (`roadmap/network-3.md`). On decisions
0210, 0572, 0576, 0577 and 0810.

## Problem

`serve` ran the lockstep host of `netplay host` with no player of its own, but the host
still took slot 0 (the first frame's roster joined it), so a dedicated server carried seven
players where a hosted session carries eight, and the eighth player's hello was silently
ignored: its game waited for a welcome until it gave up.

## Decision

- `LockstepConfig::host_plays` (default true, left out of the written settings when true, so
  earlier settings and bundles read back the same). False: the host joins no slot, its
  `local_slot` is `WATCHER_SLOT`, `set_local` does nothing, and every one of `max_players`
  slots goes to a client, from 0 up. `Host::plays` and `Host::remote_players` say so.
- Nothing changes on the wire. A client already reads the roster from frames, and host
  migration already picks the lowest slot in the roster, which no longer lists the server; the
  player who takes over keeps its slot, so `Client::into_host` always makes a host that plays.
- A hello that finds every slot taken is answered with `REFUSE` and the reason
  `SESSION_FULL` ("the session is full"), for a host that plays too: the game says why
  instead of waiting.
- `serve` sets `host_plays` false and takes `players` up to 8 (`serve::MAX_PLAYERS`). The
  host loops count players as the slots that are not the host's own, so the status line and
  report mean the same for both kinds of host.
- `serve` gains `simulate_link` (delay, jitter, loss, duplicates on its own socket), for tests
  only, the same conditions `netplay host` takes as flags.
- `net_simulate` takes `host_plays: false`: `players` are then all clients. Rollback has no
  host and refuses it.

## Why not

- A watcher as the server: a watcher is a client of some host; the server is the one that
  stamps frames.
- Slot 0 kept free for the server and slots 1 to 8: the roster and `NetPlayers` would show a
  gap, and `max_players` would no longer mean what it says.
