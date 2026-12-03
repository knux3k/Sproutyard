# 0505: Buses pause with the game's pause in the player

Date: 2026-12-03. Status: accepted (roadmap AUD-2, part "pause").

## Context

`Bus.pause_with_game` was stored by decision 0496 but did nothing until CORE-1 brought
`TimeControl` (decision 0340). A pause menu should hold the game's music and effects where
they are and carry them on afterwards, while menu sounds on other buses keep playing.

## Decision

- **What counts as paused.** The player reads `TickPause` (`marionette_core::time::paused_now`),
  the pause decided at the start of the current tick, not `TimeControl.paused` directly. So
  sound stops on the first tick the game stops, and a script that pauses at tick T lets T
  sound like it runs. Without `TimeControl` nothing is ever paused.
- **What is held.** A bus with `pause_with_game` and every bus under it (kira does not process
  the children of a paused track). New sounds started on a held bus while paused (a
  `WhilePaused` script) wait and start on resume.
- **How.** On the first paused tick the bus's own gain stage glides to silence over
  `PAUSE_FADE` (0.1 s), then its kira track pauses with an instant change scheduled just after
  the fade. On the first running tick the track resumes instantly and the gain glides back up
  over the same time. kira's own pause fade is in decibels (platform `powf`), which would
  break the cross-platform render hashes (decision 0495), so the fade is ours and linear.
  Voices keep their play position: a resumed sound carries on, it does not restart.
- **Ducking.** Voices on a held bus are silent, so they no longer trigger duck rules.
- **Reports.** `audio_render` lists `paused` per bus (the player's view); `audio_mix` shows
  `paused: true` on buses the pause holds now (the simulation's view). Both presentation:
  nothing enters the state hash, and scenes without a held bus render the same bytes.

## Alternatives

- Pausing every voice handle one by one: more calls per frame and voices started later
  would be missed; a track pause covers the whole subtree.
- Muting instead of pausing: sounds would run on silently and come back at a later point,
  which is not what a pause menu means.
- Reading `TimeControl.paused`: one tick ahead of the game, since a pause takes hold from the
  next tick.

## Focuses

Modularity: uses the existing bus field and CORE-1's resource, no new type. Tokens: one
boolean per bus in reports, shown only when true in `audio_mix`. Performance: one comparison
per bus per frame; a held bus costs nothing on the audio thread. Graphics: none.
