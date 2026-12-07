# 0506: Only what is heard is played: voices ranked by loudness, the rest keep time

Date: 2026-12-07. Status: accepted (roadmap AUD-8).

## Context

Every playing sound was a kira voice with its own track until the voice limit (decision 0498)
stole the oldest, quietest one-shot. Looping sounds were never stolen, and the player holds
at most 256 tracks, so a town of thousands of small looping sounds could not play at all, and
a sound that walked into earshot had no way to take a place from a quieter one.

## Decision

- **Two kinds of voice.** A voice is *real* (a kira sound on its own track, as before) or
  *silent*: no track, no sound. Every voice, real or silent, keeps its own clock: it adds its
  playback rate times the frame's seconds every frame, wraps at the end of a loop, and a
  silent one-shot is forgotten at its end. kira's reported position lags by a device buffer
  (one render in the mixdown), so a voice going silent cannot take its place from kira. A
  voice on a bus the game's pause holds keeps its clock still.
- **Ranking.** Every frame, after new sounds are added and every voice is heard again, voices
  are ranked by the gain the listener hears times the gain of their bus through its parents
  (decision 0496). The loudest up to `VoiceLimits::total` (48 by default) are real. A real
  voice counts 10 % louder in the ranking, so two sounds at the same level do not trade
  places every frame. Ties go to the newer voice, as the old steal order did. The ranking is
  a partial sort into a buffer the player keeps (no allocation per frame).
- **Coming into earshot.** A silent voice that ranks in starts its sound at the position its
  clock says, with its gain gliding up from zero over the usual 30 ms. A voice that has never
  been real (a sound added this frame) starts at gain as before, so scenes under the limit
  render the same bytes. A real voice that ranks out fades out over 30 ms and goes on as
  silent. Its track is kept as a spare (at most 32): the next voice woken on the same bus
  plays on it once the fade is over, because making a kira track is most of what waking a
  voice costs. Sounds that end on their own do not leave spares, so scenes that never rank a
  voice out use their tracks exactly as before.
- **One-shots that follow nothing.** A point one-shot (no entity) can never get louder, so
  ranking out stops it for good, as the old steal did (counted as stolen). The per-sound limit
  stays where it was, at start, for one-shots only.
- **Distance bands.** A silent voice that follows an entity and was heard below a quarter of
  the quietest real voice is heard again only every fourth frame (staggered by start order),
  so far crowds cost a quarter. Real voices are heard every frame.
- **Entities are found once.** A voice keeps the `Entity` it follows and reads it each frame
  through one query state the player keeps (same scene id, not off, same sound); only when
  that fails is the scene searched. The per-frame map of every `AudioSource` (an owned copy
  each) is gone. A frame of 5,000 moving sources, with about four waking and four going
  silent each frame, takes 0.34 to 0.38 ms in a release build on a cloud container (budget
  0.5 ms, `many_sound_sources_budget`).
- **Reports.** `VoiceStats` (in `audio_render`) gains `silent` (silent voices now),
  `woken` (silent voices that ranked in) and `silenced` (real voices that went silent). Only
  real voices trigger duck rules.

## Alternatives

- Stopping out-ranked loops and restarting them from the beginning: a rain loop or a market
  would jump on every turn of the head. Keeping time is what makes the switch inaudible.
- Ranking in the simulation: what is heard depends on the listener's head between ticks and on
  a player's voice limit, which are presentation. The simulation keeps deciding only what
  plays and when.
- A kira track per voice kept muted: the 256-track bound and the mixing cost would still grow
  with the scene.

## Focuses

Modularity: inside the player, no new component; the limits stay a player setting.
Tokens: three numbers more in a report. Performance: mixing cost is capped by the limit; the
frame cost per silent voice is a lookup, a gain and a compare. Graphics: none.
