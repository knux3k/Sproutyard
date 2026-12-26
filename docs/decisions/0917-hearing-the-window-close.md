# 0917: A game can hear the window closing and save first (`CloseNotice`)

Status: accepted. Builds on 0174 (`WindowControl`), 0915 (`WindowControl.close` in a headset)
and 0370 (the save host).

## Problem

The window closed as soon as the player pressed its close button or the system asked it to
close (`CloseRequested` called `exit` at once). The run's end still wrote saves that were
already asked for (0708), but the game itself never heard the close. So it could not ask for a
save of what the player had just done. In a headset the same was true: when the runtime ended
the session (the player quit from SteamVR's menu), the loop ended the session at once.

## Decision

- New resource `CloseNotice { wait_ms }` (in `engine_core::ui`). Without it, or with
  `wait_ms` 0, nothing changes: the window closes at once. A game opts in by putting it in its
  scene.
- With it, the window's close button (or the system's close) doesn't close the window. The
  window sets the directly set action `window.close` to 1, so a script reads
  `engine.action("window.close")`. The action is recorded like the pointer actions, so a replay
  hears the close on the same tick. The game saves (`engine.save(...)`) and then sets
  `WindowControl.close`. The window closes after that frame, and the run's end waits for the
  save to be written (0708).
- The window closes anyway when `wait_ms` passes (held to 100 ..= 10000 ms) or when the player
  asks to close a second time, so a stuck or slow scene can't keep the window open.
- While a close is pending, a hidden or minimized window keeps ticking, so the game can answer
  even when it would otherwise be paused.
- `Destroyed` (the window is already gone) still ends at once.
- In a headset, when the runtime moves the session to `STOPPING` and the game didn't ask to
  quit itself, the loop sets `window.close` to 1. It then runs ticks without frames, as fast as
  they run, until the game sets `WindowControl.close` or `wait_ms` passes, in wall time or in
  game time, whichever comes first. The hooks see each tick, so a save the game asks for is
  queued and written. Then the loop ends the session as the OpenXR specification requires. The
  run's report says `closed_by_game: true | false`. A runtime that loses the session
  (`LOSS_PENDING`, `EXITING` without `STOPPING`, instance loss) gives no notice, because there is
  no session left to wait in.
- Headless runs ignore `CloseNotice`, as they ignore `WindowControl`.

## Consequences

- A game that opts in must set `WindowControl.close` when it hears `window.close`. If it
  doesn't, every close waits `wait_ms`.
- A web page can't hold the tab open, so `CloseNotice` does nothing there. Its saves already go
  to page storage as they are written.
- No `unsafe`.

## Tests

- `engine-core` `a_close_notice_waits_only_when_asked_and_within_its_limits`.
- `engine-openxr` `a_game_told_of_the_session_ending_closes_itself_after_its_save` and
  `a_stuck_game_is_ended_once_its_wait_has_passed_in_game_time`.
- By hand under Xvfb with a real close message (`WM_DELETE_WINDOW`) sent to the window: a game
  that hears it saves and closes, a stuck game closes after its wait, and a scene without
  `CloseNotice` closes at once.
