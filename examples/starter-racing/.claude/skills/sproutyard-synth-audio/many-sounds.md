# Many sounds: a town, a crowd, rain

The player plays only what is heard (decision 0506). Every frame it ranks its voices by gain
at the listener times their bus gain; the loudest 48 sound (`VoiceLimits::total`), the rest
keep time silently. A silent voice that ranks in starts mid-sound, in phase, gliding in over
30 ms; a real one that ranks out fades and goes silent. Point one-shots (no entity) that
rank out stop for good. So thousands of looping `AudioSource`s are fine: give each a
`SoundSpatial` so far ones are quiet, and they cost a lookup and a compare per frame.

One emitter for many (decision 0507): `SoundField {sound, count_from, radius, volume, full}`
loops `sound` at a level from the counts in the resource `SoundCounts {layers: [{name, cell,
cells: [{x, z, count}]}]}`. It sums the cells (X and Z, `cell` metres) whose centre is within
`radius` of the entity; `full` and more plays at `volume`, fewer by the square root of the
share (a quarter of the people, half the level). Inside the radius it is all round the
listener; outside it comes from the nearest edge. `SoundSpatial` and `SoundBus` on the same
entity apply. A crowd or weather module or the game writes the counts; from Rust,
`SoundCounts::set(layer, cell, x, z, count)`.

Check without ears:
- `audio_mix` lists fields with `field` (their count) and marks sources past the limit
  `silent`; `voices` gives `real`, `silent`, `fields`, `grouped` (sum of counts).
- `audio_render` `voices`: `playing`, `silent`, `woken`, `silenced`, `fields`, `grouped`.
