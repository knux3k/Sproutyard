# Roadmap: audio (AUD)

Part of [ROADMAP.md](../ROADMAP.md). Read "Take a package" there, then "Area rules" here and
your package only. Decision numbers for this area: 0495 to 0509 (spare: none; 0509 is lent to AST-7).

## Area rules

- What the game decides about sound is simulation state (which sound, when, how loud, which
  bus): components, resources and `EventLog` entries, deterministic and hashed. What a
  machine does with it (the device, voices, a player's volume sliders) is presentation and
  stays in the player (`crates/engine-audio/src/player.rs`).
- Every audio feature must be checkable without ears: as numbers from `audio_mix`, from
  `synth_render`, or from the offline mixdown in AUD-1. "It sounds right" is an owner
  check listed in [owner.md](owner.md), never the only proof.
- The audio thread never allocates or blocks (the test
  `crates/engine-synth/tests/realtime.rs` shows the pattern). Sample banks and queues are
  bounded (`crates/engine-audio/src/bank.rs`).
- New data on a sound is a new optional component beside `AudioSource`, `SoundSpatial` or
  `Music`; do not add fields to those.
- Playing sound on a user's machine needs the owner (RULES.md rule 3); tests never open a
  device.

## AUD-1 Offline mixdown: hear a scene as numbers

- Status (AUD-1): done 2026-12-02, PR 124, level usable
- Proof (AUD-1): `cargo test -p engine-cli --test mixdown`: blend-and-sound renders to
  hash `d885e8c7b233c2d2` (600 ticks, seed 1, 48 kHz), left/right energy, no click at the
  loop point, session rendered ahead unchanged, scenario `audio` assertions. Linux x86_64.
- Unchecked (AUD-1): the same hash on Windows is first checked by the main CI run after
  merge. The device path (a track per voice, decision 0495) has not played on a device.
- Tier: Opus. Size: M. Wave: 0.
- Needs: none. Unlocks: every other audio package's proof, A11Y-1.
- Decisions: 0495.
- Touches: `crates/engine-audio/src/player.rs`, `crates/engine-agent/src/audio.rs`.

**Why.** Nobody has listened to the engine's game audio, and an agent never can. Today a
test can check `hear` numbers and music levels, but not what the mixed output contains. Every
later audio feature (buses, reverb, ducking) needs a proof an agent can read.

**Today.** `audio_mix` reports per-source gain, pan and low-pass as numbers. `synth_render`
renders a synth score offline and reports level, clipping, clicks, pitch and timing. The
whole mix only exists on a real device (`sproutyard audio-check`).

**Build.**
1. Operation `audio_render`: run a scene or session for `ticks`, drive the same player code
   through a backend that renders to memory instead of a device, and return a WAV path plus
   numbers: peak and RMS per channel, RMS in a few frequency bands, clipping count, clicks,
   and a list of onsets (time and level). Reuse the analysis in
   `crates/engine-synth/src/analyze.rs`.
2. Same input, same bytes: the render is a pure function of the scene, seed, ticks and
   input, so its hash can be pinned in a test.
3. Scenario tests may assert on these numbers (for example, "an onset within 2 ticks of
   tick 120").

**Done when.** The example scene `examples/blend-and-sound.scene.json` renders to a pinned
hash on Linux and Windows CI; a left-side source shows more energy in the left channel; a
looping sound shows no click at its loop point; the skill `sproutyard-synth-audio` (or a new
audio skill within the size limits) explains the operation; UNVERIFIED.md keeps "never
listened to" until the owner session.

## AUD-2 Mixer: buses, filters, ducking, pause

- Status (AUD-2): done 2026-12-02, PR 141, level usable
- Proof (AUD-2): `cargo test -p engine-cli --test mixdown`: muted bus silent; 1 kHz
  low-pass cuts above 6 kHz by over 20 dB; `voice` ducks `music` 6 dB in 0.2 s; 64 loud
  sounds under 0.99. Pause (PR 176): `--test audio_pause`: a `pause_with_game` bus is under
  1e-4 RMS while paused and back within 10% after, 0 clicks; others play on. Linux x86_64.
- Unchecked (AUD-2): `Player::set_bus_volume` has no test through operations; nothing has
  played on a device (OWN-2).
- Tier: Opus. Size: M. Wave: 0.
- Needs: AUD-1 (for proof). Unlocks: SHP-1 volume settings, AUD-4, CORE-1 pause of sound.
- Decisions: 0496, 0497, 0505.
- Touches: `crates/engine-audio/src/lib.rs`, `crates/engine-audio/src/player.rs`,
  `crates/engine-agent/src/audio.rs`.

**Why.** Every shipped game has separate music, effects and voice volumes, lowers music
under speech, and muffles everything under water or in a menu. None of that can be said
today.

**Today.** Every voice plays on the main track. One sub-track with a low-pass exists per
voice for rear muffling only. `AudioListener.volume` and `Music.volume` are the only gains.

**Build.**
1. Resource `AudioMix { buses }`: each bus has a name, a parent, volume, mute, low-pass and
   high-pass hertz, a reverb send, `pause_with_game`, and an optional duck rule (lower this
   bus by some decibels while another bus has active voices, with attack and release
   times). Absent resource: one `master` bus, today's behaviour.
2. New optional component `SoundBus { bus }` on an entity with `AudioSource` or `Music`.
3. The player maps buses to tracks, applies changes with short glides, and pauses and
   resumes `pause_with_game` buses with `TimeControl.paused` (CORE-1) when that exists.
4. A limiter on `master` so stacked sounds do not clip.
5. A per-user volume per bus multiplies in the player only (SHP-1 supplies the values); the
   simulation never sees it.
6. `audio_mix` reports bus gains and the duck amount; `audio_render` proves the result.

**Done when.** Mixdown tests: muting a bus removes its energy; a low-pass on `master` cuts
the high band by a stated amount; speech on `voice` lowers `music` by the set decibels within
the attack time; 64 loud sounds stay under full scale. Old scenes render the same bytes as
before. Reference docs regenerated; skill text.

## AUD-3 One-shot sounds, variations and voice limits

- Status (AUD-3): done 2026-12-02, PR 154, level usable, OWN-2 pending
- Proof (AUD-3): `cargo test -p engine-cli --test oneshot` (script calls and refusals, cues, same-seed variants, 100 one-shots under the cap with 0 clipped samples, same hash twice); `cargo test -p engine-audio` (steal order, loops kept, stop). Linux cloud container.
- Unchecked (AUD-3): nobody has listened on a device; Windows run (CI after merge); stolen counts are in `audio_render` `voices`, not `audio_mix` (no player there, decision 0498).
- Tier: Sonnet. Size: M. Wave: 0.
- Needs: AUD-2 merged (same files), SCR-1 merged (script files).
- Decisions: 0498.
- Touches: the audio crate, script prelude and typings, `crates/engine-agent/src/audio.rs`.

**Why.** A sound today needs an entity with an `AudioSource` and one of four triggers. A
script cannot simply play "hit" at a point; the porting table lists `PlayClipAtPoint` as a
gap.

**Build.**
1. `engine.playSound(sound, options)` (position or entity to follow, volume, pitch, bus) and
   `engine.stopSound(entity, fade)`. A call writes an `EventLog` entry the player acts on,
   like the existing triggers; a Rust function does the same.
2. Triggers `OnDestroy` and `OnEvent { kind }` in a new optional component, so most sounds
   need no script.
3. New optional component `SoundVariants { sounds, pitch_range, volume_range }`: the
   simulation RNG picks at trigger time, so replays sound the same.
4. Voice limits in the player: a cap per sound and in total, oldest and quietest stolen
   first; `audio_mix` reports stolen counts.

**Done when.** Script tests for each call; a mixdown shows 100 one-shots in one tick stay
under the voice cap without clipping; two runs with one seed pick the same variants;
typings, reference docs and the script skill updated.

## AUD-4 Space: reverb zones and occlusion

- Status (AUD-4): done 2026-12-10, PR 341, level usable, OWN-2 pending
- Proof (AUD-4): `cargo test -p engine-audio --test space`: a burst in a hall rings 0.3-1 s
  after it ends within 25 dB of the burst, dry and a zone the listener is outside of give the
  same bytes; decay 0.8 s measured 0.78 s, 2.5 s measured 1.92 s; behind a wall the high band
  -42 dB, low -12.6 dB; 64 occluded sources, at most 16 rays a tick. `engine-cli --test
  audio_space` (real colliders, listener in its capsule): high band -40 dB against low.
  Release `sound_space_budget`: frame 0.05 ms, reverb 0.005 core. Linux cloud x86.
- Unchecked (AUD-4): nobody has listened (OWN-2); one ray per source, so no partial walls.
- Tier: Opus. Size: M. Wave: 2.
- Needs: AUD-2.
- Decisions: 0499, 0500.
- Touches: the audio crate; reads physics through the query hooks in core.

**Build.** `ReverbZone` volumes (size, decay, wet level) blended by listener position into
the reverb bus; new optional component `SoundOcclusion` on a spatial source: a ray from
listener to source against colliders adds attenuation and a low-pass, with a cap on rays
per tick and results in `audio_mix`.

**Done when.** A mixdown in a "hall" zone has a measurably longer tail than outside it; a
wall between listener and source lowers the high band by a stated amount; costs are
budgeted for 64 occluded sources.

## AUD-5 Sound effects without assets

- Status (AUD-5): done 2026-12-06, PR 229, level usable, OWN-2 pending
- Proof (AUD-5): `cargo test -p engine-synth --test synth sfx` (15 recipes: length, peak =
  level, no clip, no DC, faded ends, seed repeats, other seed differs); `cargo test -p
  engine-cli --test synth sfx` and `--test starter` (both templates make sounds, autopilot
  test asserts `sound_request`); `--test skills`. Linux x86_64.
- Unchecked (AUD-5): nobody has listened to them (OWN-2); sample hashes are per platform.
- Tier: Sonnet. Size: M. Wave: 1.
- Needs: none.
- Decisions: 0501.
- Touches: `crates/engine-synth/src/` (presets), `crates/engine-agent/src/synth.rs`,
  `crates/engine-starter/src/template.rs`.

**Why.** A made game is silent unless someone finds or buys sounds. The engine already has a
synth; common game sounds can be recipes.

**Build.** Operation `sfx_make`: named recipes (coin, jump, land, hit, hurt, explosion,
laser, click, hover, power-up, door, footstep, error, win, lose) with a seed and a few
knobs, written as WAV files with provenance into the project. The game starter uses them by
default.

**Done when.** Every recipe renders within a stated length and level with no clipping
(`synth_render` numbers in a test); two seeds differ and one seed repeats; both starter
templates make games with sounds for their main events; the skill `sproutyard-synth-audio`
lists the recipes.

## AUD-6 More formats and a loudness check

- Status (AUD-6): done 2026-12-13, PR 437, level usable, OWN-2 pending
- Proof (AUD-6): `cargo test -p engine-audio --test formats`: OGG, MP3 and FLAC test tones (`tests/fixtures/SOURCE.md`, made here, CC0) decode to 5,513 frames each; clipped, seam, silence and loudness cases (997 Hz full-scale sine reads -3.01 LUFS). `cargo test -p engine-synth --test synth from_disk`: the three stream with no underrun. `cargo test -p engine-cli --test synth audio_check`: the operation over a folder. Linux cloud x86.
- Unchecked (AUD-6): `audio.buffer` has not been asked of a real device (OWN-2); Windows (CI after merge); loudness is whole-file BS.1770, not a true-peak or loudness-range meter.
- Tier: Sonnet. Size: S. Wave: 2.
- Needs: TLS-13 if a new dependency's licence is in doubt.
- Decisions: 0502.
- Touches: the audio crate's manifest and loader, an agent operation.

**Today.** WAV and OGG only (kira features in the audio crate's manifest); no OGG file has
ever been decoded in a test (UNVERIFIED.md).

**Build.** A small CC0 OGG test file with its source recorded, decoded and streamed in a
test; MP3 and FLAC decoding; operation `audio_check` for a file or folder: peak, loudness,
silence at the ends, a click at the loop point, sample rate, and a suggested gain. A device
buffer size option in the player.

**Done when.** Tests decode each format to pinned sample counts; `audio_check` flags a
clipped file and a bad loop in fixtures; the UNVERIFIED lines for OGG are removed.

## AUD-7 Music flow

- Status (AUD-7): done 2026-12-12, PR 405, level usable, OWN-2 pending
- Proof (AUD-7): `cargo test -p engine-audio --test music_flow`: a mixdown across a scene change is byte-identical to music that never left (cued and plain), other stems restart; a section asked mid-bar is heard from the bar line's frame, a stinger from its beat's, a cross-fade lands on the bar; a late player plays the same samples. `engine-cli --test blend_and_sound music_flow` (operations, `examples/music-flow` scenario, no clicks); stability `music-flow` long: tick p99 0.09 ms. Linux cloud x86.
- Unchecked (AUD-7): nobody has listened (OWN-2); Windows (CI after merge); a windowed run's frame-paced player; sections as other stems (horizontal) are not built.
- Tier: Opus. Size: M. Wave: 2.
- Needs: AUD-2, CORE-5.
- Decisions: 0503, 0504.
- Touches: `crates/engine-audio/src/music.rs`, `crates/engine-audio/src/player.rs`.

**Build.** Music that continues across a `SceneChange` when the next scene names the same
stems; new optional component `MusicCues { bpm, beats_per_bar, sections }` so changes of
section or intensity land on a bar; stingers; cross-fade between two `Music` entities.

**Done when.** A mixdown across a scene change shows no gap or restart; a section change
requested mid-bar starts within one tick of the next bar line; `audio_music` steers
sections.

## AUD-8 Many sources: only what is heard is played

- Status (AUD-8): done 2026-12-07, PR 264, level usable, OWN-2 pending
- Proof (AUD-8): `cargo test -p engine-audio --test many_sources`: 5,000 looping sources render within -120 dB of their loudest 48 (measured -213 dB), a woken loop and one silenced and woken match one that played all along (-184 dB), replays the same bytes, a field's level from counts; `--test mixdown` (audio_mix and audio_render counts); release budget `many_sound_sources_budget`: a frame of 5,000 moving sources 0.34-0.38 ms (0.5 ms). Linux cloud container.
- Unchecked (AUD-8): nobody has listened (OWN-2); a voice silenced during a pause fade drifts by up to 0.1 s; Windows (CI after merge).
- Tier: Opus. Size: M. Wave: 2.
- Needs: AUD-3. Unlocks: sound for crowds, towns and weather.
- Decisions: 0506, 0507.
- Touches: `crates/engine-audio/src/player.rs` and `voices.rs` beside it, `audio_mix`.

**Today.** Each `AudioSource` is a voice until the voice limit steals it (AUD-3). A town
of 5,000 small sounds would be ranked by age, not by what the listener can hear.

**Build.**
1. Sources are ranked each tick by how loud they are at the listener (distance, bus,
   occlusion where AUD-4 is on); the loudest up to the limit are real voices and the rest
   keep time silently, so one that comes into earshot starts mid-sound.
2. New optional component `SoundField { sound, count_from, radius }`: one emitter that
   stands for many (a crowd, rain on a roof, a forest), its level and width driven by a
   count per cell that a module or the game supplies. NAV-5 and WLD-14 can feed it.
3. Distance bands as elsewhere: far sources are checked every few ticks.
4. `audio_mix` reports real, silent and grouped counts.

**Cost.** 5,000 sources ranked in 0.5 ms a tick; real voices capped (default 48), so the
mixing thread's cost does not grow with the scene.

**Done when.** A mixdown of 5,000 sources equals within a stated level the mixdown of
only its loudest 48; a source that comes into earshot is in phase with one that played
all along; replays sound the same; the budget line.

## AUD-9 Direction for headsets: sound placed round the head

- Status (AUD-9): done 2026-12-10, PR 318, level usable, OWN-2 pending, OWN-3 pending
- Proof (AUD-9): `cargo test -p engine-audio --test head` (mixdowns, each ear measured):
  treble tilt at the near ear front -1.9 dB, back -7.3 dB at the same delay; 6 kHz over
  10 kHz up +2.7 dB, down -9.7 dB; far ear 32 frames late (0.66 ms); a 3 degree a frame turn
  and a 90 degree jump: level steps under 0.75 dB per 10 ms, no added roughness; `auto`
  without a headset byte-identical to panning. Release `engine_budgets
  sound_round_the_head_budget`: 48 voices add 0.035 of a core (bound 0.1). Cloud x86 cores.
- Unchecked (AUD-9): nobody has listened (OWN-3 line); point one-shots and fields stay panned.
- Tier: Opus. Size: M. Wave: 2.
- Needs: AUD-2. OWN-2 and OWN-3 for listening.
- Decisions: 0508.
- Touches: the audio crate's player (a new file).

**Today.** Direction is left and right panning with a low-pass behind the listener. In a
headset, above, below and in front sound alike.

**Build.** New optional component `SoundHead` on the listener: each real voice gets a
time difference between the ears, a head-shadow filter and an elevation cue computed from
a head model (no measured data set to license), cross-faded as the head turns; distance
gets a near-field boost inside 1 m for sounds at the hand. It reads the head pose the
headset module records. Player settings choose it; panning stays the default on speakers.

**Cost.** Per real voice two short filters: 48 voices under a tenth of one core on the
mixing thread; nothing on the tick.

**Done when.** A mixdown test tells front from back and up from down by measured
differences between the ears' signals; a turning head gives no clicks (level steps under
a stated bound); listening on a headset is listed for the owner.

**Later.** Spoken lines with captions (A11Y-1 supplies captions), mouth shapes, voice chat.
