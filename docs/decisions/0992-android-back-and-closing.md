# 0992: Back is Escape on Android, and a closed game ends its process

Date: 2026-12-27. Status: accepted. Amends 0915 (`keep_escape`) and 0592 (Android app).

## Problem

- The Back button did nothing: winit takes the key as `BrowserBack`, which no game binds. For an app
  that targets Android 16 the system no longer sends the key at all.
- `package.keep_escape` was not read on Android, so a pause menu on Escape closed the game.
- Games made with the menus kit pause on Escape, but their packages closed on it, on every system.
- Android keeps the process of a closed app for its next start. winit makes one event loop per
  process, so a game that quit from its own menu could not start again until Android dropped the
  process.

## Decision

- The window turns Back into Escape before anything else reads the key.
- A game with `keep_escape` asks for the key on Android 16 (`enableOnBackInvokedCallback="false"`) and
  gets `key:Escape`. Any other game leaves Back to Android 16, which goes to the home screen and
  keeps the game; on older versions Back closes it, as Escape does on a desktop.
- The Android manifest carries `keep_escape` and `title_card`, as a desktop package's does.
- `game_make` sets `package.keep_escape` for templates with the menus kit; they have a Quit button.
- `android_main` ends the process half a second after the game closed. The wait lets Android finish
  the activity first; ending at once would look like a crash.

## Consequences

- Google calls the Android 16 attribute temporary. When it goes, the game needs a Java callback.
- The device check starts the app a second time after it closed.
