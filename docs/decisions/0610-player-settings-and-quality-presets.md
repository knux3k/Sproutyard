# 0610: Player settings file and quality presets

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance), 4 (graphics).

## Context

A shipped game had no options: no file per player, no quality presets, no volumes the player
chooses (roadmap SHP-1). Settings differ per player and machine, so they must never enter
the state hash, and a recording must replay the same whatever the player chose.

## Decision

- **A new crate `marionette-settings`**, small (core, host and input only) and always built:
  every shipped game has an options screen. It holds the keys, the file, the module and the
  host. The renderer and the audio player do not depend on it: the host fills unregistered
  resources they already read (`QualityOverrides`, `UiPlayerScale`) or calls the player.
- **The file** (`marionette.settings`, version 1) is `{"format", "version", "values"}`. Only
  values that differ from their default are written, so a game's new default reaches players
  who never changed it. A key the game does not know is kept as written and not used. A value
  that does not fit its key (type, range, choice) is replaced by the default with one note in
  the game's log; a file that is not JSON or not version 1 gives the defaults with one note. A
  broken settings file never stops a game. Writes use the crash-safe writer (decision 0077).
- **Built-in keys**: `window.mode` (windowed, fullscreen), `window.size` (`WxH` or empty for
  the game's size), `sync` (vsync, mailbox, immediate), `frame_cap` (0 to 1000, 0 none),
  `quality` (low, medium, high), `render_scale` and `brightness` (0.5 to 2), `ui_scale` (the
  player UI scale's range, decision 0522), `language` (text, empty for the game's own),
  `a11y.subtitles`, `a11y.reduce_motion`, and `volume.<bus>` (0 to 1) for `master`, `music`,
  `effects`, `voice` and any other bus name of the game's `AudioMix`.
- **Game keys** are declared in `marionette.json` under `"settings"`: name `game.<name>`, type
  number (with `min`, `max`), bool, choice (with `choices`) or text, and a `default`. The
  `game.` prefix keeps a later built-in key from taking a game's name. A malformed declaration
  is refused with `settings.game_key`.
- **Quality presets** are a table in core (`marionette_core::quality`): `low`, `medium`,
  `high`. Each preset only lowers or scales looks the scene turned on (shadow map size,
  cascades, level-of-detail sizes, render scale, bloom, ray tracing) and sets the window's
  multisampling; `high` changes nothing. The player's render scale multiplies the preset's;
  brightness multiplies tone-mapping exposure (a scene without tone mapping is unchanged until
  colour grading exists, REN-5). The overrides are applied to the extracted frame, never to
  the world, so every preset gives the same state hash, and a scene drawn without the
  resource is drawn exactly as before.
- **Volumes** go to the sound player's per-bus volume (decision 0497). Without an `AudioMix`
  the `master` volume is put on the main track; once buses exist the master bus carries it.
- **Window keys** apply when the window opens (a running window keeps its mode until the next
  start; live changes need a window-loop hook, left for UI-6).
- **Operations** `settings_get` and `settings_set` read and change a file with the same code;
  `scene_run` and `marionette run` take `settings`, and `audio_render` applies its volumes.
  Without a file a run uses the defaults in memory. Packaged games keep
  `<data>/<game>/settings.json` beside their saves, and the packaging smoke run checks that a
  value survives two runs of the binary.

## Consequences

- Scenes, recordings and hashes without settings are unchanged; the drift hash stays.
- A game that needs its own preset table waits for a later package (presets are engine
  data for now).
- Unchecked without a person: a real window opening full screen or at the saved size from the
  file, volumes heard on a device.
