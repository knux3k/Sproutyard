---
name: sproutyard-package-game
description: Package a game for players (Windows, Linux, Steam Deck, Steam Frame, web, Android phones, Google Play). Use when asked to build, ship or zip a game.
---

# Package a game

One command builds the game's binary (cargo profile `dist` when the workspace has it, else release), copies the runtime files and licenses,
writes `game.package.json`, and zips the folder. The binary plays the entry scene when started
with no arguments.

## Steps

1. See what this machine can build and what the package will hold:
   `sproutyard package --list <game-folder> --json` (operation `package_targets`).
   Check `game.entry`, `game.features` and `game.left_out` (assets no scene or script names).
   `unlicensed` must be empty: each image, model, sound or font needs a license record.
2. Build: `sproutyard package <game-folder> --target <t> --json` (operation `package_build`),
   `--target` repeatable, or `all`. Targets: `windows-x64`, `linux-x64`, `steamdeck`,
   `steam-frame`, `web` (a folder for a web host), `android` (an APK) and `google-play` (the store's upload file): `android.md`.
   Output: `dist/<game>-<target>/` and `.zip`.
3. Read each result: `smoke` is `passed` when the binary ran the entry scene headless here;
   other targets say `skipped`. `glibc_required` must be 2.31 or lower. `pack` counts what
   went into `game.pack`: the files plus textures, mesh levels and scripts prepared for a
   fast first start. `--loose` keeps every file loose instead.

## Settings (optional, `marionette.json` under `package`)

`entry` (default `scenes/main.scene.json`), `title`, `window` (e.g. `1280x800`), `exclude`
(globs), `features`, `keep_unreferenced`. An asset loaded by a name built at run time is not
seen by the reference check: list it in a scene or set `keep_unreferenced`.

## Traps

- `package.pack`: a model does not load or a script does not strip; every scene must
  validate too. `pack.corrupt` from a player's game: a damaged install, reinstall it;
  `package_pack_check` reads a pack back.
- `windows-x64` builds only on Windows.
- Linux targets need zig and cargo-zigbuild plus link-time sysroots in
  `SPROUTYARD_SYSROOT_X86_64` / `SPROUTYARD_SYSROOT_AARCH64` (the engine repository has a
  script that makes them). Error `package.toolchain` names what is missing.
- `package.glibc`: the binary was linked against a newer glibc; build through zigbuild.
- A game with its own `Cargo.toml` is built from it and needs exactly one binary.
- A scene with `XrRig` makes a VR package: headset first, window if none. On Windows put
  `openxr_loader.dll` in the game folder.
- Packages always carry gamepad input (Linux sysroots hold libudev for it) and saving; saves go
  to the player's data folder (`%APPDATA%` or `~/.local/share`), not the game folder.
- A player's crash leaves `crashes/crash-<time>-<n>/` in the same data folder (newest five;
  log in `logs/sproutyard.log`, 2 MiB at most). Replay it from the game folder:
  `sproutyard replay <folder> --json` (operation `crash_replay`): `reproduced`, `tick`, `error`.
  `state_diff` reads its `snapshot` slot with `dir` set to the folder.
- A problem that is not a crash: the game calls `engine.reportProblem(note)` (the `menus` kit
  does on a `menu.report` button), which leaves `crashes/report-<time>-<n>/`; `crash_replay`
  runs it to its tick and `reproduced` means the state hash came back. From a live session:
  `report_capture`.
- `package.no_license_record`: the asset (its path is in `file`) has no record. Fix: fetch it
  again with `pool_fetch` (brings `asset.json`), keep its `<stem>.provenance.json` from
  generation, place owned assets with `prefab_instantiate` (brings `record.json`), or ask a
  person for a `*.license.json` declaration covering it (agents must not write one). The
  package's `CREDITS.txt` and `credits.json` list every asset from these records.
- A package on a real device: the player runs `<game> device-check` in the package folder and sends back `device-report.json` (files, same hash twice, scenario, short stability run).
- Uploading to Steam, signing, or sending a package to anyone is the owner's call: ask first.
