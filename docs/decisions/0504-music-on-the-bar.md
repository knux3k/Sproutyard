# 0504: Music on the beat: tempo, sections and stingers

Date: 2026-12-12. Status: accepted (roadmap AUD-7).

## Context

`Music` (decision 0075) changes layers the moment `intensity` changes, so a fight starting
mid-bar brings the drums in off the beat. Games want section changes and stingers on the
beat, decided in the simulation so replays and saves hear the same.

## Decision

- **`MusicCues { bpm, beats_per_bar, sections: [{name, intensity}], stingers: [{name, sound,
  mix, on_bar}] }`**, a new optional component beside `Music` (fields are never added to
  `Music`). A section is a named intensity, which fits vertical layering: the stems keep
  playing and the layers the intensity selects come in or go out.
- **`MusicBar`**, the playing state, added by the engine on the first tick: `tick` (ticks
  played since the piece started, back to 0 once it fell silent), `section`, `intensity`
  (what the layers follow now), and requests `next`, `stinger`, `crossfade_to`. With cues,
  `Music::intensity` is what was asked for and `MusicBar::intensity` what plays.
- **Lines from integer ticks.** Tick `t` covers the music from `t * dt`; a bar or beat line
  is the first tick at or after it, computed as `floor(t * dt / period)` in `f64` with a
  `1e-9` bias. Plain IEEE operations, so every platform agrees, and a change is never more
  than one tick late (none at all at 120 BPM and 60 Hz).
- **On the bar line**: a waiting section, else a changed `Music::intensity`, then a
  cross-fade. **On the beat** (or bar, with `on_bar`): a stinger, logged as a non-positional
  `sound` event on the music's bus at `mix * volume`. Events: `music_section`,
  `music_intensity`, `music_stinger`, `music_crossfade`, `music_cue_unknown` (a name the
  cues lack, dropped).
- **The player places the stems by the clock**: a piece with a `MusicBar` starts at
  `(tick - 1) * dt + 0.01` s (the 10 ms is kira's clock lead), each stem wrapped at its own
  length, so a player started after a load or late plays the same samples (measured).
  Pieces without a bar start at 0 as before, so pinned mixdown hashes are unchanged.
- **Operations**: `audio_music {section, stinger, crossfade_to}` (names checked against the
  cues); `audio_mix` lists `bars` (section, intensity, bar, beat, steps to the next bar
  line, waiting requests).

## Alternatives

- Horizontal sections (each a loop region or its own stems): a later step; named
  intensities need no new player path and match the stems games already have.
- The clock in the player (kira clocks): not saved, not hashed, and an agent could not read
  it; the simulation clock is.
- Fields on `Music`: changes the hash of every scene with music.

## Focuses

Modularity: two optional components. Tokens: `bars` in `audio_mix` only when cues exist.
Performance: a few float operations per piece per tick (stability `music-flow`: tick p99
0.09 ms over 216,000 ticks, release, cloud x86). Graphics: none.
