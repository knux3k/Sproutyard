# Settings: options screen, quality presets, volumes

A player's settings (window, quality, volumes, UI scale, language) are their own, kept in a
file per player (`settings.json` beside a packaged game's saves). They never enter the state
hash, and no system or script reads them.

1. Built-in keys: `window.mode` (windowed, fullscreen), `window.size` (`1920x1080`, empty =
   the game's), `sync` (vsync, mailbox, immediate), frame_cap (0 = none; with vsync it acts
   below the display's rate), `auto_scale` (true: the render scale moves in steps of 0.05
   between `auto_scale.min`, 0.5 to 1, and `auto_scale.max`, 1 to 2, to hold
   `auto_scale.fps`; 0 = the cap, else the display), `quality` (low,
   medium, high), render_scale and `brightness` (0.5 to 2), ui_scale (0.75 to 2),
   `language`, `a11y.subtitles`, a11y.reduce_motion, `a11y.captions`, `a11y.caption_size`
   (0.75 to 2), `a11y.caption_background` (0 to 1; page `access.md`), `volume.<bus>` (0 to 1; `master`,
   `music`, `effects`, `voice` or any `AudioMix` bus), `audio.direction` (auto, pan, head:
   sound round the head, page `head-sound.md` of the VR skill), `audio.buffer` (auto, 64 to
   2048 frames: the sound device's buffer), `xr.eye_gaze` (false; page `gaze.md` of the VR skill).
   Input options (decision 0689), applied where devices become actions, so recordings
   and hashes do not depend on them: `input.toggle` (action names, commas, or `*`: a tap
   holds until the next tap), `input.press_for_hold` (a `hold_ticks` binding counts on the
   press), `input.dead_zone` (sticks, 0 to 0.9; 0 = the binding's), `input.sensitivity`
   (sticks and mouse, 0.25 to 4), `input.swap_sticks`, `input.one_hand` (off; left: face
   buttons read the D-pad; right: D-pad reads face buttons, left stick reads right stick).
   game_speed (0.25 to 2) reaches a game only when its scene has resource
   `GameSpeedSetting {min, max}`: the host sends recorded action `time.speed`, which sets
   `TimeControl.scale` when it changes.
2. A game's own keys go in `marionette.json`: `"settings": {"game.fov": {"type": "number",
   "default": 90, "min": 60, "max": 110}}` (types number, bool, choice with `choices`, text;
   names start with `game.`).
3. Options screen without a script: a `UiButton` plus `SettingButton {key, value}` (value as
   text: `low`, `0.5`, `true`). Show values with `{setting:quality}` in any `UiText`.
   From a script, set resource `SettingsRequest {key, value}`.
4. The answer is action `settings.set` for one tick: 1 applied, -1 unknown key, -2 bad value,
   -3 not saved; `settings.value` carries the new value as a number (a choice: its place).
5. Presets only lower looks the scene turned on (shadow size, cascades, level of detail,
   render scale, bloom, ray tracing, multisampling); `high` changes nothing, every preset
   hashes the same. Window keys apply at the next start.
6. Check: `settings_get` / `settings_set` on a file; `scene_run` with `settings` answers
   requests as a window does; `audio_render` with `settings` applies its volumes;
   `sproutyard run --settings <file>`.
