---
name: marionette-synth-audio
description: Make sound in code and check it without speakers - synth voices, filters, envelopes, streamed music, offline render to numbers or WAV. Use when a game needs synthesised or streamed audio, or audio must be verified.
---

# Procedural and streamed audio

The synth runs on the audio thread. The game sends it commands through a lock-free queue and
never blocks it. Nothing in the callback allocates or locks (a test counts allocations).

## Check a sound with numbers first

1. List sounds: `marionette op synth_patches`. Presets: `pluck`, `pad`, `bass`, `lead`,
   `thump`, `wind`, `bell`. A `custom` patch names only the fields it changes.
2. Write a score (JSON, times in seconds): `notes` with `at`, `dur`, `note` (MIDI) or `hz`,
   `velocity`, `patch`; `streams` with `file`, `at`, `gain`, `looping`; `master` gain changes.
3. `marionette op synth_render '{"file":"x.score.json","wav":"out/x.wav","envelope_ms":250}'`
   gives `report` (peak, rms, dc, clipped, max_step, dominant_hz, first_sound_frame), `stats`
   (stolen, dropped, late, underruns) and `hash`. A score is a few lines of JSON.
4. Read it: pitch matches `dominant_hz`; `clipped` is 0; `max_step` far above the signal slope
   is a click; `first_sound_frame` is the exact start; `envelope` shows when it is loud.
   Do not pin this `hash` across platforms; pin tolerances.

## Check a scene's whole mix

`marionette op audio_render '{"scene":"x.scene.json","ticks":300,"wav":"out/x.wav"}'` runs the
real sound player into memory (`session` instead: rendered ahead, left unchanged). `report`:
`left`/`right` peak and rms, `bands` rms, `clipped`, `clicks`, `onsets` (tick, level). Its
`hash` is the same on every platform: pin it. Scenarios assert with
`{"audio":{"onset_tick":120,"within":2,"clicks_at_most":0}}`.

## Buses

`resource_set` `AudioMix {buses:[{name, parent, volume, mute, lowpass_hz, highpass_hz,
reverb_send, pause_with_game, duck:{when, db, attack, release} or null}]}`; put a source or
`Music` on one with `SoundBus {bus}`. `master` limits peaks to 0.98. Check with `audio_mix`
(`buses`) and `audio_render` (`buses`: gain, `duck_db`, `duck_db_max`, `paused`). With
`TimeControl`, a `pause_with_game` bus and those under it hold while paused and carry on after
(0.1 s fades). Players' own volumes: `Player::set_bus_volume`, never in the scene.

## One-shots, cues, variants, limits

`engine.playSound`/`stopSound` or `marionette_audio::play_sound` log requests. No script: `SoundCues {cues:[{when:"OnDestroy"|{OnEvent:{kind,anywhere}}, sound, volume}]}`;
`SoundVariants {sounds, pitch_range, volume_range}` picks by sim RNG. The player keeps at
most 12 voices per sound, 48 in all (the quietest one-shot goes); see `audio_render` `voices`.

## In a game (Rust)

- `marionette_audio::SoundPlayer::start_synth(voices)` plays a synth on the device and returns
  a synth host whose `handle` takes commands: `note_on(at, id, hz, velocity, patch)`,
  `note_off`, `master`, `install(slot, generator)`.
- `at` is a frame of the synth timeline: `handle.now() + handle.frames(0.1)` is 100 ms ahead,
  sample accurate. A command that arrives late runs now and counts in `stats.late`.
- Own sample code: implement `marionette_synth::Generator` (`render` adds into the buffer; no
  allocation, locks or I/O inside) and `install` it. Preallocate in `new`.
- Long music and ambience: `open_stream(path, stats, settings)` then `install` the source.
  A ring of about a second is in memory. WAV and OGG, any rate.

## From a game module (systems see only the world)

- Sounds made in code: fill `marionette_audio::SoundBank` (`insert(name, rate, Arc<[f32]>)`,
  mono, bounded) and play them as `bank:<name>` from an `AudioSource` or a `sound` event.
  `SoundPitch { rate }` on the entity (or `pitch` in the event detail) sets the playback rate.
- Synth notes and generators: push synth commands into `marionette_audio::SynthOutbox`; the windowed
  player starts a synth on first use and forwards them each frame. `live`, `rate` and `now`
  are written back; headless nothing plays (bounded, counted in `dropped`).

## On the real device

`marionette audio-check --seconds 8 --voices 64` plays a stress run and reports
`slow_blocks` (callbacks slower than the audio) and underruns; exit 0 is clean, 2 means no
device. Run it only on a PC that is idle, and exit what you start.
