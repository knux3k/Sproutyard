# 0781: An Android game declares every configuration change

Status: accepted. Amends 0592 (Android app).

## Problem

For a configuration change that a manifest does not declare, Android destroys the activity and
makes it again. `NativeActivity` then waits for the game thread to end. winit 0.30 only logs that
event, so the thread never ends and the app stops answering. The manifest left out a new system
language, text size, bold text, colour mode, mobile network and changed asset paths. The last one
comes by itself soon after a start or an install, and hung the device check now and then.

## Decision

`android:configChanges` lists every change the SDK in use knows. The names since SDK 31, 34 and 36
go in only from that SDK on, as `aapt2` refuses a name it does not know.

## Alternatives

- Ending the process when the activity is destroyed: winit does not pass the event on, and the
  player would lose the place in the game.
- Running the device check again when it hangs: players would still meet the hang.

## Consequences

- A package built with an SDK before 36 can still hang when asset paths change: build with 36.
- Android can also destroy an activity for its own reasons ("Don't keep activities" in the
  developer options). That still hangs until winit passes the event on.
- A game does not hear that the language or text size changed; it reads them at the next start.
