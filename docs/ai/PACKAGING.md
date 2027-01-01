# Packaging games

Normative for game packages (decision 0140). Read when you package a game, add a target, or
change what a package holds.

## One command

```bash
sproutyard package games/cloudstep                       # this machine's own target
sproutyard package games/cloudstep --target steam-frame  # repeat --target, or --target all
sproutyard package --list games/cloudstep                # targets this machine can build, files a package holds
```

Same as operations `package_build` and `package_targets` (MCP group `package`). Output:
`dist/<game>-<target>/` and `dist/<game>-<target>.zip` (folder name inside the zip). Flags:
`--out`, `--no-zip`, `--no-smoke`, `--debug`.

| Target | Rust target | Built with | Runs in |
| --- | --- | --- | --- |
| `windows-x64` | `x86_64-pc-windows-msvc` | cargo, on Windows only | Windows 10/11 |
| `linux-x64` | `x86_64-unknown-linux-gnu` | cargo zigbuild (glibc 2.31) | any Linux with glibc >= 2.31 and Vulkan |
| `steamdeck` | `x86_64-unknown-linux-gnu` | same binary as `linux-x64` | Steam Linux Runtime 3.0 (sniper) |
| `steam-frame` | `aarch64-unknown-linux-gnu` | cargo zigbuild (glibc 2.31) | Steam Linux Runtime 3.0 ARM64 (sniper) |
| `server-linux-x64` | `x86_64-unknown-linux-gnu` | same as `linux-x64`, with `netplay` and no `gamepad` | any Linux with glibc >= 2.31; opens no GPU, window, sound or headset device |
| `web` | `wasm32-unknown-unknown` | cargo (profile `web`), then `wasm-bindgen` at the `Cargo.lock` version | a WebGPU browser, from any static web host |
| `android` | `aarch64-linux-android` (+ `x86_64-linux-android` when installed) | cargo with the NDK's clang per ABI, then `aapt2`, `zipalign`, `apksigner` | Android 8.0+ phones, tablets, standalone headsets; Vulkan or GLES 3 |

A server package (decision 0572) holds `<game>-server` and `server.json` (the game's own, else its
entry scene on UDP 27015 for one player) beside the usual files; started with no arguments it
serves that session, and `sproutyard serve <config>` is the same command. `--target all` leaves it
out; a game with its own Rust binary cannot use it.

A web package (decision 0590, docs/ai/WEB.md) is a folder to upload: `index.html` (the page),
`engine_web.js` and `engine_web_bg.wasm` (the engine's modules, about 24 MB, 6.7 MB gzipped),
`env.js`, `game.pack`, licenses, credits, `game.package.json` (with `page`, `module_bytes`,
`module_gzip_bytes`) and a README on hosting. `--target all` leaves it out. Refused: a game with
its own Rust binary, or `--loose`. TypeScript jobs run in the browser's own WebAssembly
(decision 0759); saves go to the browser's storage (decision 0755). No smoke run: the engine-web browser test
plays one.

### Android

An Android package (decisions 0592, 0593, 1001) holds `<game>.apk`, licenses, credits, README and
`game.package.json` (plus `android_id`, `abis`, `min_sdk`, `target_sdk`, `debug_signed`). The
APK has no Java code: `NativeActivity` loads `lib/<abi>/libengine_android.so` (crate
`engine-android`), which unpacks `assets/` (manifest, `game.pack`, icon, splash) into the app's
folder once per package and plays it with the desktop player. Its pack holds ASTC and ETC2
texture blocks instead of BC7; phones get the phone quality presets. Settings: `android_id`
(default `org.sproutyard.<name>`), `window` (wider than tall locks landscape, taller portrait).
Signed with the debug key (and debuggable) unless `SPROUTYARD_ANDROID_KEYSTORE`,
`SPROUTYARD_ANDROID_KEY_ALIAS` and `SPROUTYARD_ANDROID_KEY_PASS` name the owner's key.
`--target all` leaves it out. Refused: own Rust binary, `--loose`, VR. No smoke run: CI's
`package` workflow job `android` installs it on an emulator and runs the device check
(`scripts/android-device-check.py`): `files/check.json` in the app's folder makes it run the
entry scene headless (hash equal to the desktop's) and then in the window, sent home and back,
writing `files/check-result.json`. The skill page `android.md` of `sproutyard-package-game`
has the `adb` commands.

A closed game's process ends half a second later. Reopened within that time, the new start ends
the old process at once and counts on Android to start the game again in a new one (decision
1001).
Known fault: in versions up to 0.9.1, and wherever Android does not start it again, that one
reopen shows nothing and the next works.


### Google Play

`--target google-play` (decision 0991, `crates/engine-package/src/play.rs`) builds the same app as
`android` and writes it as `<game>.aab` with Google's `bundletool`, signed with `jarsigner`, plus
`PLAY-CHECKLIST.md`. A build stops when it breaks a rule of the store: a target SDK under 36, or a
library that devices with 16 KB memory pages cannot load (checked for APKs too). What the game's
owner must still give is listed, not refused: `play_problems` in `game.package.json` and
`warnings` of `package_build`. The rules and the day they were read are constants in `play.rs`;
read them again about once a year (Play moves the target SDK each August). Licences and credits
are inside the app (`assets/licenses/`, `assets/CREDITS.txt`), in APKs too. `--target all` leaves
it out.

## What a package holds

- The binary, named after the game (`marionette.json` `name`). With no arguments it reads
  `game.package.json` beside itself and opens a window on the entry scene; with arguments it is
  the full CLI (`./cloudstep run scenes/main.scene.json --headless`). On Windows a
  double-clicked game drops its console window; start errors show in a message box.
- The game's runtime files, same layout as the game folder. Left out: `tests/`,
  `build.ops.json`, `providers.json`, `README.md`, `*.recipe.json`, `*.approval.json`,
  `*.provenance.json` (CREDITS.txt credits the asset), the project's notes (`brief.json`,
  `AGENTS.md`, `CLAUDE.md`, `docs/`), dot files, a Rust game's `Cargo.toml`/`src/`, and any file under `assets/` whose name no scene,
  map or script names (listed in `left_out`; `package.keep_unreferenced` keeps them).
- `game.package.json`: entry, title, window, target, features, newest glibc needed, every
  file's size and SHA-256.
- `licenses/`: the engine's MIT and Apache-2.0 files, and `THIRD-PARTY.txt` listing every
  linked crate with its license and license files (identical texts once), then
  `crates/engine-package/notices/BUNDLED.txt`: what no crate folder shows (decision 0981).
- Saves (autosave, F5, F9) go to `%APPDATA%\<game>\saves` on Windows and
  `$XDG_DATA_HOME/<game>/saves` (default `~/.local/share`) on Linux, never the game folder.
- `README.txt` for the player, with Steam Deck and Steam Frame steps on those targets.

VR games (a scene with `XrRig`, decision 0190) get `"vr": true` in the manifest: the binary
tries the headset through OpenXR first (saves, settings, bindings, mods and crash folders as
in a window, decision 0770) and opens a window when no runtime or headset answers
(`xr.no_*`). Linux and the Frame use the system OpenXR loader; on Windows put
`openxr_loader.dll` in the game folder (the build warns when it is missing).

The engine binary gets `gamepad` (decision 0172), `save` (decision 0076), `physics`, `audio`, `anim` and `ui3d` (decision 0290; a `UiPanel` needs it) and only the other runtime features the game uses: `script` when it has
TypeScript, `jobs-ts` when text names `JobData`, `JobSchedule` or `engine.jobs` (wasmtime is
about 12 MB), `xr` when a scene has an `XrRig`. A game with its own `Cargo.toml` (decision 0062) is built from that package.

Game settings in `marionette.json` (all optional):

```json
"package": { "entry": "scenes/main.scene.json", "title": "Cloudstep", "window": "1280x800",
             "exclude": ["assets/wip/**"], "features": ["script"], "keep_unreferenced": false,
             "icon": "art/icon.png", "splash": "art/splash.png", "version_name": "1.2.0" }
```

The game's face (SHP-3, decision 0614), all optional, none changes a package that omits them:
`icon` is a square PNG of 64 to 256 pixels (256 is best) and `splash` any PNG, both named relative to
the game folder; `version_name` is one to four dotted numbers (default: `version` as `N.0.0`). The icon
is the window and task bar icon of the packaged game; on Windows it and the version, title and
original file name are also written into the executable (Explorer, task bar, properties; pure Rust,
`editpe`), on Linux the package gets `<game>.png` and `<game>.desktop` (copy them to
`~/.local/share/icons` and `~/.local/share/applications` to list the game in a launcher). The
splash is drawn once into the window, centred on black with its own proportions, as soon as the
window exists and before the scene loads. The manifest records the three keys. A bad icon or
splash file is refused when the game is read (`package.game`); a file that fails to decode at run
time is logged and the default look stays.

Escape (decision 0915): a packaged game's window closes on Escape unless `"keep_escape": true`
is under `package`. Then the game sees `key:Escape` (a pause or start menu) and quits by setting
`WindowControl.close`, as `run --keep-escape` does in development. A packaged game that uses its
own `Cargo.toml` reads the same key. In a headset, `WindowControl.close` ends the session.

Start card (decision 0940): a packaged game opens on a "Made with Sproutyard" card for about two
seconds, in a window or a headset; any key, click, touch or button skips it, and no tick runs
under it. `"title_card": false` under `package` turns it off. `run --title-card` and
`xr --title-card` show it in development.

Saving on close (decision 0917): with resource `CloseNotice { wait_ms }` in the scene, the
window's close button and SteamVR's quit don't end the game at once. The game sees action
`window.close` at 1, asks for a save, then sets `WindowControl.close`. After `wait_ms` (100 ms
to 10 s), or a second click on close, the window closes anyway.

Build variants (SHP-6, decision 0618): `"variants": {"demo": {"entry": "scenes/demo.scene.json",
"exclude": ["levels/**"], "constant": 3}}` under `package`; `sproutyard package --variant demo`
builds `<game>-<target>-demo` with that entry, the extra excludes and `variant` in the manifest.
The packaged game has the resource `BuildVariant {name, constant}` (a script reads it with
`engine.resource("BuildVariant")`) and its session peers refuse peers of another variant.

## Checking a package on a device

One command per device (PLT-4, decision 0594). A person puts the package folder on the device
and runs, in it:

```bash
./cloudstep device-check            # Windows: cloudstep.exe device-check
```

It runs four checks (the listed files are there with their sizes; the entry scene runs to one
hash twice; a scenario test agrees with that hash; a short seeded stability run, rendered when
the scene has a camera and a GPU answers) and writes `device-report.json` in the current
folder. Send that file back. Exit code 1 means a check failed; the file says which. The hash is
the same on every platform: compare it with the one from another machine. It holds no host
name, user name or path. Flags: `--out`, `--ticks` (default 600), a folder argument for a
package that is not beside the program. A game folder works too (no `files` check).

Not covered: gamepads (a person presses buttons), a high-refresh screen, a headset. OWN-8 lists
those.

## Build machine setup

- Windows target: Rust (MSVC) on Windows. A Linux machine cannot build it.
- Linux targets: `pip install ziglang`, `cargo install cargo-zigbuild --locked`,
  `rustup target add x86_64-unknown-linux-gnu aarch64-unknown-linux-gnu`, then
  `scripts/package-sysroots.sh target/sysroots` and export the two variables it prints
  (`SPROUTYARD_SYSROOT_X86_64`, `SPROUTYARD_SYSROOT_AARCH64`). The sysroots hold the ALSA
  and udev (gamepad) libraries of Ubuntu 20.04 (glibc 2.31) so the binary never links the build machine's newer one.
- `google-play` also needs SDK platform 36 or newer and `SPROUTYARD_BUNDLETOOL` naming
  `bundletool-all-<version>.jar`.
- Android target: the Android SDK (`ANDROID_HOME`) with build-tools and a platform, the NDK
  r26+ (`ANDROID_NDK_HOME` or under the SDK), Java, libclang, and
  `rustup target add aarch64-linux-android x86_64-linux-android`. GitHub's Ubuntu runners have
  the SDK, NDK and Java.
- A Linux build machine whose own glibc is 2.31 or older builds its own architecture with plain
  cargo and needs neither.

Builds use the workspace's cargo profile `dist` (fat LTO, decision 0101) when `Cargo.toml` defines
`[profile.dist]`, else `--release`; `--debug` builds debug.

Checks every package run makes: the Linux binary's newest `GLIBC_` symbol version must be <= 2.31
(`package.glibc`), and when the binary can run on the build machine it runs the entry scene
headless for 60 ticks (`package.smoke`).

## Steam Frame facts (Valve's Steamworks pages, read 2026-11-13)

- SteamOS on a Snapdragon 8 Gen 3 (ARM64); Vulkan is the native graphics API; x86 games run
  through FEX, Windows games through Proton plus FEX, Android through a container layer.
- Native Linux ARM64 builds use runtime "Steam Linux Runtime 3.0 ARM64 (sniper)", chosen in the
  SteamOS Devkit Client upload (fields: Local Folder, Start Command, Runtime).
- VR: OpenXR recommended; Frame Verified needs at least 72 fps at 1728x1728 per eye in normal
  play and support for the Frame controllers.
- VR games start in the headset through OpenXR; other games play as a flat window.

## Gaps

- Gamepads never tested on a Deck or Frame: Steam Input may present the built-in controls as a
  virtual pad; keyboard-and-mouse layouts also work.
- VR packages never ran on a real headset or in the Frame's runtime. `device-check` exists
  (above); no report from a real device has come back yet (OWN-8).
- Ray tracing is not tested on ARM64: Mesa's llvmpipe crashes in its JIT with ray queries
  on, so the ARM64 CI job sets `SPROUTYARD_RAY_TRACING=0`. The Frame's own GPU is unchecked.
- No code signing (Windows SmartScreen warns on first start), no macOS target, no Steam depot
  upload (use SteamPipe with the zip contents).
