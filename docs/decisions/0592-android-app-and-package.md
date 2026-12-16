# 0592: Android app, its activity glue and the `android` package target

Date: 2026-12-16. Status: accepted. Package PLT-3. Focuses 1, 3, 4. Owner reviewed the
foreign-call glue (2026-12-16) before it was written.

## Decision

- An APK holds no Java or Kotlin: `android.app.NativeActivity` (`hasCode="false"`) loads
  `lib/<abi>/libengine_android.so`, crate `engine-android`, through winit's
  `android-native-activity` backend (the `android-activity` crate). Its `android_main` is the
  only Android-only code (`src/activity.rs`): unpack the package from the APK's assets into the
  app's folder, set the runs root there, build the event loop from the app handle and call
  `engine_cli::phone::play`, the desktop packaged player. Errors go to `files/error.txt`.
- The only `unsafe` is `#[unsafe(no_mangle)]` on `android_main`: the name must be exact for
  `android-activity` to find it. Every foreign call stays inside `android-activity` and `ndk`.
  `repo_hygiene` now also catches unsafe attributes (`unsafe(`), and lists `activity.rs`.
- Surface loss: winit's `suspended` drops the window, surface, GPU and renderer, lifts every
  finger (`Gestures::cancel_all`, no tap), loses focus and stops the clock; `resumed` makes
  them again and keeps the simulation. `frame_stats.suspends` counts it.
- Touch: the window feeds winit's touch events to `Gestures` (`touch.*` actions, 0591); the
  first finger is also the cursor and left button, so a tap presses a `UiButton`.
- The `android` target (`package --target android`, never in `all`): `cargo build` of
  `engine-android` per installed ABI (arm64-v8a always, x86_64 for emulators) with the NDK's
  clang, `libc++_shared.so` beside it; assets = the manifest, `game.pack`, icon and splash;
  `aapt2 link` (min SDK 26, target the newest platform), the zip written again by
  `engine_package::zip` (resource table and pack stored), `zipalign -p 4`, `apksigner`. Signed
  with the owner's key from `SPROUTYARD_ANDROID_KEYSTORE`/`_KEY_ALIAS`/`_KEY_PASS` (the password
  passed as `env:`), else the debug key (then `debuggable`, so `run-as` reads the app folder).
  App id `package.android_id`, else `org.sproutyard.<name>`. Refused: own Rust binary, loose,
  VR (XR-4 later). Features: the game's runtime ones without `gamepad` and `xr`.
- Device check: `files/check.json` (`{"ticks": n}`) makes the app run the entry scene headless
  (the `scene_run` hash) and then play the same ticks in the window, writing
  `files/check-result.json`. CI's `package` workflow job `android` packages Cloudstep, runs it
  on an x86-64 emulator (API 34) with home-screen-and-back cycles, and requires the device hash
  to equal the desktop's, every tick played and at least one suspend
  (`scripts/android-device-check.py`).

## Rejected

- A Gradle project or `cargo-apk`/`xbuild`: a Java build system or another tool to install
  for what is five SDK commands; `cargo-apk` is unmaintained.
- GameActivity: needs Java code and an AAR in the APK; NativeActivity is enough for a game
  that draws itself and has no text fields yet.
- Reading the pack from the APK in place: an `AAsset` is not a file; unpacking once per new
  package keeps the desktop's mount and save code unchanged.
