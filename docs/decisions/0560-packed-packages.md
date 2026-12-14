# 0560: Packages are packed by default, `--loose` keeps the old layout

Date: 2026-12-14
Status: accepted (roadmap package AST-12)

## Decision

1. `package_build` (and `sproutyard package`) first loads every scene of the game
   (`check_scene`, as `scene_validate` does) and refuses the build on the first errors, then
   writes the game's runtime files and the results prepared from them (decision 0559) into
   `game.pack` beside the binary, and names it in `game.package.json` (`"pack": "game.pack"`).
2. Files that something opens by path outside the loaders stay loose as well: `marionette.json`
   (the settings host reads the game's keys), `server.json`, the icon and splash, and native
   libraries (`.dll`, `.so`, `.dylib`) the operating system loads.
3. The binary mounts the pack named by the manifest beside it before anything loads, for every
   command (play, `run`, `screenshot`, replay, the smoke run). A missing or damaged pack ends
   the run with its `pack.corrupt` error and asks the player to reinstall; it never plays a
   half-read game.
4. `loose: true` (`--loose`) keeps the layout of decision 0140: every file loose, no pack,
   nothing prepared, no scene check.

## Why

The pack is what makes start-up faster and patches smaller, so it is the default; the loose
layout stays for a game that patches single files by hand or wants to read its files in the
package folder.
