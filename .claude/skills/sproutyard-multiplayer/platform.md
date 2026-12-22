# Achievements, cloud saves and Steam

Page of skill `sproutyard-multiplayer`.

## Achievements, stats, cloud saves

1. Write `*.achievements.json` (format `marionette.achievements`); check it with
   `sproutyard op achievements_check '{"file":"data/game.achievements.json"}'`. Ids must equal
   the API names set up on the store's site.
2. Use a `engine_platform::Tracker` over `engine_platform::OfflinePlatform` (tests, no store) or `Steam::platform()`. Call
   `store` at checkpoints, not every tick. Achievements never go in the scene.
3. Leaderboards and presence: `engine_platform::{Leaderboards, Presence}` (decision 0215).
   `find`, then `upload`/`download`; answers come from `poll`, one per request. Keep the
   game's own best when an answer says `found: false` or `ok: false`.
4. Cloud saves: Steam Auto-Cloud on the store's site needs no code; otherwise
   `sync_dir(save_folder, &[".msave"], cloud)` at start and after each save. A
   `.cloud-conflict` file means both machines changed a save: ask the player, then rename
   it over the save (theirs) or delete it (mine) and sync again. A save deleted on another
   machine stays as `<name>.cloud-deleted`. Saves in parts come back in `in_parts`, not synced:
   use Auto-Cloud. With the HTTP backend, pull first.

## Steam

- Crate `engine-steam`, added by the game only. It loads `steam_api64.dll` /
  `libsteam_api.so` from next to the executable at run time. That file comes from the game
  developer's own Steamworks SDK download: never commit it to the engine repository.
- Development: `steam_appid.txt` next to the executable (480 is Valve's public test app).
  Check a machine with the crate's `steam_check` example.
- Only a person can accept Valve's agreements, pay for an app id or log in to Steam.
