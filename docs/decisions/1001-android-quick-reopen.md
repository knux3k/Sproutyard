# 1001: A quick reopen on Android ends the old process at once

Date: 2027-01-01. Status: accepted. Amends 0992.

## Problem

A closed game's process ends 500 ms after the close. A start inside that time runs in the old
process, where winit cannot make a second event loop: the game did not open, and the next try did.
The same run also aborted in a UI thread (`pthread_mutex_lock called on a destroyed mutex`) while
`std::process::exit` ran the C libraries' destructors.

## Options

1. A shorter wait: narrows the time and does not close it.
2. Keep one event loop for the life of the process: `android_main` returns to end the activity, and
   winit's `run_app` consumes the loop.
3. Notice the second start and end the process at once; Android starts a launch whose process died
   again in a new one.

## Decision

Option 3, in safe Rust. Both ends of the process are a `SIGKILL` to itself through `rustix`, which
runs no destructors. The device check waits for the old process before its restart, then reopens
once more as soon as the activity is destroyed and logs whether the process was still alive.

## Consequences

- The relaunch is Android's behaviour, not the engine's. The check cannot hit the window on every
  run.
- The signal cuts off no save or settings write. It is sent only after the player's run has
  returned (the second start checks a flag set then): background writes are flushed as the window
  closes (0708), the save and platform writers drain their queues and join when dropped, and
  settings are written inline. Written data stays with the kernel when its process is killed.
