# Android packages (phones, tablets, standalone headsets)

`sproutyard package <game-folder> --target android --json` makes `dist/<game>-android/` with
`<game>.apk` (signed, ready for `adb install -r`), licenses, credits, README and
`game.package.json` (`android_id`, `abis`, `min_sdk`, `target_sdk`, `debug_signed`). `all`
never includes it: name it.

## What the build machine needs

- Android SDK (`ANDROID_HOME`) with `build-tools` (aapt2, zipalign, apksigner) and one
  `platforms;android-NN`, NDK r26 or newer (`ANDROID_NDK_HOME`, or under the SDK), Java (for
  apksigner and keytool), libclang, and
  `rustup target add aarch64-linux-android x86_64-linux-android` (x86-64 is for emulators;
  arm64 is required). `package.toolchain` names what is missing. GitHub's Ubuntu runners have
  all but the Rust targets and libclang.

## What a game gets

- Android 8.0 or newer; Vulkan, else OpenGL ES 3. Textures are prepared as ASTC and ETC2
  blocks; quality presets `low`, `medium`, `high` are the phone versions (smaller shadows,
  lower render scale, no ray tracing).
- Touch arrives as `touch.*` actions (skill `sproutyard-write-script`, page `touch.md`); the
  first finger is also the mouse, so buttons work. A keyboard or mouse works when plugged in.
- When the app leaves the screen the window and GPU are dropped and the clock stops; the game
  goes on when it comes back.

- Back is `key:Escape` for a game with `package.keep_escape` (made games with menus have it), so
  it opens the pause menu. Without it, Android 16 goes to the home screen and keeps the game;
  older Androids close it.

## Google Play

`--target google-play` makes `dist/<game>-google-play/<game>.aab`, the file Play Console takes,
and `PLAY-CHECKLIST.md`: what is missing, answers for Play's forms, the steps only the owner can
take. Give the owner that file. `warnings` and `play_problems` list what is missing: fix those
you can (`android_id`, `version`, `icon`, `privacy_url`), ask for the rest.

- Needs SDK platform 36 or newer, a JDK, and `SPROUTYARD_BUNDLETOOL` naming
  `bundletool-all-<version>.jar` (github.com/google/bundletool).
- `package.privacy_url`: the https address of the privacy policy. The game must show it too: with
  the `menus` kit set `privacy` in the controller's `ScriptInit`, and the credits screen has it.
- A bundle does not install by itself: `java -jar $SPROUTYARD_BUNDLETOOL build-apks
  --bundle=<aab> --output=x.apks --connected-device`, then `install-apks --apks=x.apks`.
- No purchases or ads in the engine yet. Accounts, keys, forms and publishing are the owner's.

## Settings (`marionette.json` under `package`)

`android_id` (default `org.sproutyard.<name>`; dot-separated parts starting with a letter),
`window` (wider than tall locks landscape, taller locks portrait, unset follows the device),
`icon` (the launcher icon), `title`, `version_name`; `version` is the version code.

## Signing

Without settings the APK is signed with the debug key and marked debuggable: fine for testing,
refused by stores. To sign with the owner's key set `SPROUTYARD_ANDROID_KEYSTORE`,
`SPROUTYARD_ANDROID_KEY_ALIAS` and `SPROUTYARD_ANDROID_KEY_PASS` (never write the password in a
file or command). Publishing to a store is the owner's call.

## Refused

A game with its own `Cargo.toml`, `--loose`, or a scene with `XrRig` (no OpenXR on Android yet).
Gamepads are not built in.

## Device check (needs the debug-signed APK)

```bash
adb install -r dist/<game>-android/<game>.apk
echo '{"ticks": 600}' | adb shell "run-as <app-id> sh -c 'mkdir -p files && cat > files/check.json'"
adb shell am start -n <app-id>/android.app.NativeActivity
adb shell run-as <app-id> cat files/check-result.json
```

The app runs the entry scene headless (its `headless_hash` equals the desktop's
`sproutyard run <entry> --headless --ticks 600 --seed 0`), then plays the same ticks in the
window. `windowed.frames` has frame times and `suspends`. A start that fails leaves
`files/error.txt`.
