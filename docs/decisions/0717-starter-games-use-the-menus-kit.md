# 0717: Made games use the menus kit: a title scene and a pause menu

Date: 2026-12-06. Status: accepted (UI-6 follow-up, AI-6 templates). Focuses 1 (modularity),
2 (limited context), 4 (graphics/feel: a game that opens on a title, not on play).

## Decision

- `TemplateDef.kits` is read: a template that lists `"menus"` gets the kit. `game_make`
  copies the kit's scripts and prefabs into `scenes/kits/menus/` through the kit installer
  (the record in `marionette.json`, edits kept, `.kit-new` beside a changed file), without the
  kit's demo scene and its own tests (the game has its own).
- The recipe `build.ops.json` builds `scenes/title.scene.json` first (camera in the brief's
  background, the title, slot, settings, sound, video, controls, language, accessibility,
  credits, confirm and loading screens) and adds the controller in play mode (`start: "play"`)
  with the pause, settings and dialog screens to `main.scene.json`. New game loads
  `main.scene.json`; Title screen in the pause menu loads `title.scene.json`.
- `marionette.json` gets `package.entry: scenes/title.scene.json`, so a packaged game opens on
  the title. The autopilot test and the idle test still run the main scene.
- The input map gains the kit's `ui.*` and `menu.pause`; `restart` moves from the pad's Start
  (the pause button) to North. The controls page is rewritten for the template's own actions
  (the kit's page names `jump` and `action`, which a maze lacks).
- Two new tests per game: `title.test.json` (Enter picks New game, the main scene loads) and
  `pause.test.json` (the pause key opens the menu once and closes it once).
- The kit gets a `title` parameter (the game's name on the title screen, stored only when
  given, so the kit's own hashes stay) and `start: "play"`.
- The refresh rebuilds the title scene with the main one; hand edits go in `custom.ops.json`
  (main scene) or the kit's files (theme, prefabs).
- The starter digest of decision 0664 moves (`5eeb4f0b0702c74c` to `1da5b425b0aef998`): games
  made after this have the kit and the two tests. It hashes the names of kit files, not their
  bytes, so a kit change does not move it.

## Why

A game that opens straight into play has no way to pause, change a setting or quit. The kit
is tested; the starters are the first users that prove "kit in a made game" works.
