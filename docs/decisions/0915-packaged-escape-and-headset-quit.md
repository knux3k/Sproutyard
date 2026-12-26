# 0915: A packaged game may keep Escape, and `WindowControl.close` quits a headset too

Status: accepted. Builds on 0174 (`WindowControl`) and 0190 (OpenXR).

## Problem

- A packaged game opens its window with the default window flags, so Escape closes it before
  the game ever sees `key:Escape`. A start or pause menu on Escape can't work in a shipped
  game. In development, `run --keep-escape` already keeps it.
- In a headset, the loop asked the runtime to end the session only for `--frames` and `--ticks`.
  A game's Quit button sets `WindowControl.close`, which closes a window, but in a headset it did
  nothing.

## Decision

- `package.keep_escape` (default false) in `marionette.json`. The packager writes
  `"keep_escape": true` into the package manifest only when it is set, so other packages keep
  the same manifest. The packaged host reads it and opens the window as `run --keep-escape`
  does.
  - A replay of the packaged game reads it too, so the replay sees the same keys.
  - Games with their own `Cargo.toml` (0911) start through the same host, so they read it the
    same way.
  - Web and Android packages don't read it. A browser and a phone handle Escape and Back
    themselves.
- After a frame's ticks, the headset loop reads `WindowControl.close` as the window loop does.
  When it is set, the loop asks the runtime to end the session (`request_exit`). The session
  then runs down through stopping and exiting, as the OpenXR specification requires, and the
  run ends normally, with its report and saves.

## Consequences

- A game that keeps Escape must give the player a way to quit, such as a menu item that sets
  `WindowControl.close`. The window's close button and the system's own close still work.
- No `unsafe`.
