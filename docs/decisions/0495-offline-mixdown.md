# 0495: Offline mixdown through the player's own code

Date: 2026-12-02. Status: accepted (roadmap AUD-1).

## Context

Nobody can listen to the engine's game audio from a cloud session or CI, and an agent never
can. `audio_mix` gave the gain and pan the listener hears per source and `synth_render` a
score's samples, but the mix a player actually hears (kira voices, glides, the rear
low-pass, music stems on one clock) existed only on a sound card. Every later audio package
(buses, ducking, reverb) needs a proof an agent can read, and the package asks for a hash
pinned on Linux and Windows.

## Decision

- **Same code, other backend.** `Player` takes kira's backend as a type parameter with the
  device as its default (`Player<B: Backend = DefaultBackend>`). `MemoryBackend` owns kira's
  `Renderer` and renders on the caller's thread. One generic parameter instead of a second
  player, so the mixdown cannot drift from what the device plays. Existing callers write
  `Player::new` as before.
- **Tick then audio.** `marionette_audio::render(sim, ticks, rate)` steps one tick, calls
  `Player::frame` as the windowed runner does after each frame, then renders exactly the
  frames of that tick (frame `round(t * dt * rate)` ends tick `t`, so it never drifts). A
  session is rendered ahead and restored, event log included; it is heard from its current
  tick on. Bounded at 120 s (46 MB at 48 kHz).
- **Same bytes on every platform.** kira's volumes are decibels turned back into gain with
  the platform `powf`, and its filter uses the platform `tan`; these differ in the last bit
  between C libraries. Every voice and music stem now plays on its own kira track whose one
  effect (`fx.rs`) holds a linear gain and the state-variable low-pass with a `libm`
  coefficient, gliding both over 30 ms. Sounds and tracks stay at 0 dB, which kira
  multiplies by exactly 1. Stops glide the gain to zero and then stop instantly. The
  built-in sounds and music stems are generated with `libm` too. What remains is `+ - * /`,
  `sqrt`, `floor`, `fmod` and `libm`, all exact or identical across platforms.
- **Numbers.** `audio_render` returns peak and RMS per channel, RMS in four bands (low,
  low-mid, high-mid, high, from averaged spectra), clipped samples, clicks (a jump above 0.1
  that is 6 times the mean jump on both sides, so noise does not count), onsets (a 10 ms
  window 6 dB above the one before; tick, seconds, level; at most 64 listed) and the FNV hash
  of the sample bits; optionally a 16-bit WAV. Output stays under 2 KB.
- **Scenario assertions.** A scenario's `audio` assertion (onset near a tick, peak, clicks,
  clipping) runs its ticks inside the mixdown.

## Alternatives

- A separate offline mixer: simpler to make deterministic, but it would test itself, not the
  player.
- Pin the hash per platform, or a hash of rounded samples: a one-ULP difference in a gain
  flips some rounded sample in any render of seconds, so neither holds; and a per-platform
  pin needs a Windows run before merge, which pull requests do not have.
- kira's mock backend: keeps its frames private.

## Focuses

Modularity: no new crate, the player stays one type. Tokens: one operation, bounded output.
Performance: one track and one cheap effect per voice (a multiply, and a filter only on
spatial sources); `tan` once per cutoff change, not per frame. Graphics: none.
