# 0501: Sound effects are recipes the engine renders, not assets

Date: 2026-12-06. Status: accepted (roadmap AUD-5).

## Context

A made game was silent unless someone found or bought sounds. The synth already renders
offline, but a `Patch` has no pitch sweep, and a jump, laser or hit is mostly a sweep or a
noise burst.

## Decision

- **Recipes in the synth crate.** `marionette_synth::sfx` holds 15 named recipes (coin, jump,
  land, hit, hurt, explosion, laser, click, hover, power-up, door, footstep, error, win, lose).
  Each is a few layers (oscillator or filtered noise with an exponential pitch or cutoff sweep
  and an envelope) built from the existing `dsp` blocks, mono, 44.1 kHz. A recipe plus
  `SfxParams { seed, pitch, length, level }` gives the same samples every time on one
  platform; hashes are not pinned across platforms (the oscillator uses the platform's `sin`).
- **Seed.** The seed jitters pitch and timing by a few percent and changes the noise, so two
  seeds differ for every recipe. The knobs are pitch and length multipliers and `level`.
- **No clipping by construction.** The finished buffer is scaled so its peak is exactly
  `level` (default 0.8, at most 0.99); the last 5 ms fade out; length is capped at 2.5 s.
- **Operation `sfx_make`.** Writes `<dir>/<name>.wav` (default `assets/sfx`, 16-bit, the same
  stereo WAV the synth writes) and lists each file in `<dir>/asset.json`
  (`marionette.pool_asset/1`, origin `made`, with recipe, seed and knobs per file), so the
  packager's credits cover it (decision 0621) and no new record format is needed. The answer
  has the report numbers per file (length, peak, rms, clipped).
- **Starter.** Each template lists which recipe plays on which game event
  (`TemplateDef.sfx`). `game_make` writes the files for the brief's seed and puts the event to
  file map in CONFIG as `sfx`; the script plays it when it emits the event. A game without the
  files plays nothing, it does not fail.

## Consequences

- The starter golden digest (`templates_make_the_same_games_as_before`) moved: games now
  carry `assets/sfx/`, a `sfx` map in CONFIG and an `announce` helper in the scripts. The
  digest lists the WAV names only, because their samples depend on the platform's `sin`.
- The starter's autopilot test also asserts that at least two `sound_request` events happen.
