# 0614: The game's own face: icon, version, splash

Date: 2026-12-11. Status: accepted. Focuses 1 (modularity), 3 (performance), 4 (graphics).

## Context

A packaged game showed the engine's default window icon, no product version and a blank window
until its first frame (roadmap SHP-3). Windows shows an executable's icon and version fields in
Explorer, the task bar and the properties dialog; Linux shows a desktop entry's icon.

## Decision

- Three optional keys under `package` in `marionette.json`: `icon` (a square PNG, 64 to 1024
  pixels a side), `splash` (a PNG) and `version_name` (text such as `1.2.0`; default
  `<version>.0.0` from the numeric `version`, else `0.0.0`). A game with none of them packages
  exactly as before.
- The icon becomes the window and task bar icon (read from the PNG at start), the executable's
  icon and version resource on Windows (written by the pure-Rust `editpe` crate, so no `unsafe`
  and no C tool), and `<game>.png` plus `<game>.desktop` on Linux.
- The splash is drawn once into the window as soon as the surface exists, before the renderer
  and the scene are built, so the player sees it until the first frame replaces it.
- The manifest records `icon`, `splash` and `version_name`; the packaged binary reads them from
  there, so the packaging crate stays out of the game binary.
