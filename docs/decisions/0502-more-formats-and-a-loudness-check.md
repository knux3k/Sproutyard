# 0502: More sound formats, a loudness check and a device buffer setting

Date: 2026-12-13. Status: accepted (roadmap AUD-6).

## Context

The player decoded WAV and OGG only, no OGG file had ever been decoded in a test, and an agent
that cannot listen had no way to find a clipped file, a loop that clicks or a track far too
quiet. The device buffer size could not be set.

## Decision

- **Formats.** kira's `mp3` and `flac` features (symphonia decoders, MPL-2.0 like the ones
  already linked, accepted in decision 0648) on the audio crate, and the same two on the synth's
  disk streamer, so a long OGG, FLAC or MP3 streams like a WAV. A format is named by its first
  bytes, never its extension.
- **Test tones, not found sound.** The OGG, MP3 and FLAC fixtures are a quarter second of a
  generated 440 Hz sine, made with ffmpeg for this repository (CC0), a few KB in all, with the
  command recorded beside them. Nothing third-party is needed to prove a decoder.
- **`audio_check`** (`engine_audio::check_sound`, operation in `engine-agent`): peak (dBFS),
  samples at full scale, integrated loudness, silence at both ends, the jump where the loop
  meets itself and a suggested gain. Loudness is ITU-R BS.1770: K-weighting computed for the
  file's own rate, 400 ms blocks every 100 ms, the -70 LUFS absolute gate and the -10 LU
  relative gate (a file shorter than a block is one block). A mono file counts as one channel,
  so a full-scale sine reads -3.01 LUFS. Maths is f64 through `libm`: the same on every machine.
- **Flags** are stable codes: `clipped` (three or more samples at full scale), `peak_hot` (over
  -1 dBFS), `silent`, `silence_lead`, `silence_tail` (over 0.1 s under -60 dBFS), and, only when
  the caller says `looping`, `loop_click` (the seam jump over 0.02 and over 6 times the file's
  rms step between neighbours) and `short_loop` (under 0.1 s). The suggested gain aims at
  `target_lufs` (default -16) and stops where the peak would pass -1 dBFS; `gain_limit` says
  which one set it.
- **Bounded answer.** A folder is searched four levels down, 200 files at most, 64 MB per file;
  flagged files come first, 8 listed by default (`limit`, at most 50).
- **Device buffer.** Player setting `audio.buffer` (`auto`, 64 to 2048 frames), read when the
  sound player opens, `Player::with_buffer`. Clamped to the device's range; a device that
  refuses the request opens with its default. Presentation only, never in a state hash.

## Consequences

No scene, hash or reference image changes. No real device has been asked for a buffer (OWN-2).
Loudness here is a whole-file measure for finding problems; it is not a true-peak or
loudness-range meter.
