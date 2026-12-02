# 0498: One-shot sounds as logged requests; cues, variants and voice limits

Date: 2026-12-02. Status: accepted (roadmap AUD-3).

## Context

A sound needed an entity with an `AudioSource` and one of four triggers. A script could not
play "hit" at a point (`PlayClipAtPoint` was a porting gap), and nothing capped how many
voices a busy scene started.

## Decision

- **Requests are events.** `engine.playSound(sound, {at, follow, volume, pitch, bus})` and
  `marionette_audio::play_sound` write a `sound_request` event; `engine.stopSound(entity,
  fade)` and `stop_sound` write `sound_stop`. The script crate knows only these event shapes,
  not the audio crate. In the effects stage the audio module turns each request into the same
  `sound` event an `AudioSource` writes (gain and pan from `hear`), so headless runs see it
  and the player has one path. A request with `follow` of an entity that exists carries the
  entity's id and `request: true`; the player re-hears it every frame from the entity's place
  and `SoundSpatial` (including Doppler). Calls are checked in the script (`script.bad_value`,
  `script.no_entity`). At most 256 requests are served per tick (`sound_request_dropped`).
- **Cues need no script.** New optional component `SoundCues { cues }`, each cue
  `{ when, sound, volume }`; `when` is `OnDestroy` or `OnEvent { kind, anywhere }` (an event
  of that kind naming this entity as `entity` or `other`, or any event with `anywhere`; once
  per tick per cue). `OnDestroy` needs the entity's place and settings after it is gone, so
  core gained `DestroyHooks` (like `RayCaster`: a module adds a function in `init`); the
  script stage's destroy calls each hook before the despawn and logs what it returns. Only
  destroys by `engine.destroy` are seen (`entity_delete` is an edit, not a tick event).
- **Variants.** New optional component `SoundVariants { sounds, pitch_range, volume_range }`
  on an entity: every sound started for it (an `AudioSource` trigger, a cue, a `playSound`
  that follows it) draws from the simulation RNG in a fixed order (index, pitch, volume) and
  only for what varies, so a plain component costs no randomness and a replay sounds the same.
  The component adds no field to anything existing; scenes without it hash as before.
- **Voice limits are the player's.** Every voice is now listed (before, only the first 48
  followed ones). Defaults: 12 per sound, 48 in all (`Player::set_voice_limits`). A new
  one-shot at a limit stops the quietest voice (ties: the oldest) among those it may replace
  (the same sound for the per-sound limit, any for the total), or is dropped when it is
  quieter than all of them. Looping sounds count but are never stolen and never dropped. A
  stolen voice fades out over the usual 30 ms glide (`fx.rs`, linear, no kira decibels).
  `stopSound` fades over its own seconds the same way. Counts (started, stolen, dropped, peak,
  per sound for the first 32 sounds) are in `Player::voice_stats`.
- **Where stolen counts show.** `audio_render` reports `voices`. The roadmap text named
  `audio_mix`, which has no player (it reads the world only), so the counts could not be
  there.
- **Mixer.** The mixer's list of unfollowed one-shots (for ducking) went: every voice is now
  in the player's list, which the mixer reads.

## Consequences

- A busy scene past the limits now drops or steals sounds it used to start; the old limit
  (48 followed, any number unfollowed) was not a cap on sound. `blend-and-sound` and the
  pinned mixdown hash are unchanged.
- Not done: a per-bus or per-sound voice limit set from the scene (a resource would need an
  owner decision on where presentation ends); `pause_with_game` still waits for CORE-1.
