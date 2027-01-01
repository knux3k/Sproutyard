# 0817: Sessions from inside a game

Date: 2027-01-01. Status: accepted. Package NET-21 (`roadmap/network-3.md`). On decisions 0190,
0564, 0570, 0698, 0811, 0812, 0818, 0819 and 0990.

## Problem

Lockstep sessions ran only from `netplay` and `serve`, without a screen. The window and the
headset loop pace the simulation themselves; a hook could feed input but not say which ticks
run. A game could not host, join by code, leave or follow a new host from its own menus, and
`engine-sdk` had nothing of `engine-net`.

## Decision

- `Session` (`engine-net`, feature `join-code`) owns the link, the `Host` or `Client` and this
  player's input. It has no type parameters. `host`, `join`, `watch`, `leave` and `rejoin` only
  note a wish; the next frame does it, so they are safe to call from anywhere in a tick. Names
  are looked up on a thread of their own: a slow answer never stops a frame.
- A game registers one function, `EngineBuilder::sessions(menu)`, the way it registers a gaze
  function (0990). It gets `&World` and `&mut Session` after every tick. It cannot change the
  world, which by then is everybody's.
- One new hook in each live loop, `run_tick(sim, due)`: may the next tick run now? Its default is
  the loop's own clock, so a game without sessions runs as before. A session answers with the
  host's frames and puts the frame's input in place. A second hook, `tick`, comes after each tick.
- While a session plays, nothing typed, pressed or tracked on this machine goes into its world.
  `LocalInput` (`engine-input`) works the player's actions out beside it, with the same bindings,
  options and action sets; the session sends the values, and they come back as `p<n>.<action>`.
- A loop without a screen calls `Session::advance(sim, now, each_tick)`.
- `HELLO` and `RESUME` end with the player's name (at most 48 bytes, control characters out); the
  host tells everyone in a `NAMES` message. Nobody checks a name. The session protocol is 4.
- A host that leaves says so, and the next one takes over at once, not after the time-out.
- The player's own machine: closing the window leaves the session first, and a guest neither saves
  nor loads. The labels `session.status`, `.code`, `.players` and `.problem` show in any `UiText`
  as `{setting:session.code}`; like the settings' labels they are in no hash.
- `engine-sdk` exports these names under its feature `netplay`, and `examples/session-game` is a game
  written on them alone.
- The skill page `sessions.md` took the skills' listing 124 bytes past its ceiling of 18,000. The
  ceiling stays: the smallest page, on imports between scripts (598 bytes), moved into the
  `game-data.md` page of the same skill, whose line in the skill names it.

## Why not

- A `Session` resource that systems read: each machine's would differ, and a system that looked at
  it would put the worlds out of step. The roster every machine agrees on is `NetPlayers`.
- Operations to host and join: an operation changes a scene or asks something. This is a live
  link of one running game, and `netplay` and `serve` are there for scripts.
- The session pacing the loop itself: a headset's loop waits for its display. The session only
  says yes or no to each tick.

## Limits

- Text typed in a session stays on the machine: the frames carry numbers.
- A window that stops its loop while hidden stops the session with it: a guest falls behind and
  catches up, a hidden host holds everybody.
- A session without a relay takes players by address only.

## Checked

`examples/session-game`, test `sessions`: three processes host, join by code, read the roster, walk,
leave, come back into the same slot and play on when the host leaves, with no hash different. It
found that a player who came back lost the others' held actions. Test `live`: a simulated headset
(Monado) and a window (X11), each in a session with a game without a screen, run only the ticks they
are handed, equal hashes. `engine-net --test session_type`: the same over plain addresses, a save
loaded by the host while a key is held, and joins that cannot work.
