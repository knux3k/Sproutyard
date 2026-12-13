# Music on the beat, across scenes

Decisions 0503 and 0504. Add `MusicCues` beside a `Music` (fields all required):

```json
"MusicCues": { "bpm": 120, "beats_per_bar": 4,
  "sections": [ { "name": "calm", "intensity": 0 }, { "name": "chase", "intensity": 3 } ],
  "stingers": [ { "name": "hit", "sound": "builtin:beep", "mix": 0.5, "on_bar": false } ] }
```

A section is a named `intensity`. With cues, a section or a changed `intensity` lands on the
next bar line, a stinger on the next beat (`on_bar`: bar). The engine adds `MusicBar` on the
first tick: `tick`, `section`, `intensity` (playing now), and requests `next`, `stinger`,
`crossfade_to` (another `Music` id). Ask with
`audio_music {id, section | stinger | crossfade_to}` or from a script:
`self.patch("MusicBar", { next: "chase" })` once `self.get("MusicBar")` exists.
`audio_mix` shows `bars`: section, bar, beat, `ticks_to_bar` (steps until a waiting request
has landed). Events: `music_section`, `music_intensity`, `music_stinger`,
`music_crossfade`, `music_cue_unknown`.

Across a `SceneChange`: give the next scene a `Music` with the same `layers` sounds in the same
order (any id); it takes over levels and bar clock and the player keeps the stems playing,
no gap. Other stems start afresh. Cross-fade: `crossfade_to` stops this piece and starts that
one, each over its own `fade`; without cues it happens at once.

Check: `audio_render` across the change (no clicks, steady level); events at bar ticks
(120 BPM 4/4 at 60 Hz: bars every 120 ticks).
