# 0991: A `google-play` package target, checked against the store's rules

Date: 2026-12-27. Status: accepted. Builds on 0592 (Android app). Focuses 1, 2.

## Problem

Google Play takes new games only as an app bundle, and `android` made only an APK. Nothing said
which other rules a game breaks: the target SDK was whatever platform was installed, and NDK r27
aligns libraries to 4 KB unless told otherwise. The licence texts lay beside the APK, so a player
who got the app alone never had them.

## Decision

- Target `google-play` (never in `all`): the `android` target's app, linked by `aapt2` in its proto
  form, made into `<game>.aab` by Google's `bundletool` (`SPROUTYARD_BUNDLETOOL` names the jar) and
  signed by `jarsigner`. Both targets in one run share one build of the libraries.
- What the engine controls stops the build: a target SDK under 36, or a library whose segments are
  not aligned for 16 KB memory pages (`play::check_pages` reads the ELF headers; APKs get it too).
  `engine-android`'s build script passes the linker flags for that.
- What only the game's owner can give is listed: `play_problems` in the manifest, `warnings` of
  `package_build`, and `PLAY-CHECKLIST.md` with links, answers for Play's forms and the owner's
  steps. The bundle is still written, so it can be tested.
- `package.privacy_url`: Play asks every app for a privacy policy, in the store and in the app. The
  `menus` kit shows the address on the credits screen (`privacy`).
- Licences and credits go into the app (`assets/`), for APKs too.
- The manifest declares OpenGL ES 3, so the store hides a game from devices that cannot draw it.

## Rejected

- Writing the bundle format ourselves: it saves one download, but the format is Google's to change
  and its tool checks what it writes.
- Failing the build on a missing key, icon or policy: a test build needs none of them.
- Purchases and ads: both need Java code in the app, which the owner reviews first (RULES.md).
- Asset packs for games over the download limit: no game is near it. The limit is checked.

## Consequences

- The rules change about once a year. They are constants with their date in `play.rs`.
- CI runs the bundle on an Android 16 emulator with 16 KB pages (`package` workflow).
