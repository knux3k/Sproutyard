# 0692: Effects pack kit

Date: 2026-12-11. Status: accepted (KIT-15). Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics). The kits area had no spare number left (see 0731); this is
the lowest spare of the accessibility range that no package lists.

## Decision

- The kit `effects` is six prefabs, `hit_flash`, `dust`, `sparks`, `smoke`, `explosion` and
  `sparkle` (the pickup sparkle), and one script, `effect.ts`, the whole script of every
  prefab's root. A game plays an effect with one call:
  `engine.spawnPrefab("kits/effects/<effect>.prefab.json", { at })`, the file listed in the
  scene's `PrefabSet`.
- One effect is one prefab file holding everything it needs: the root carries the script and a
  `SoundCues` cue on its own event `effect.played`, so the sound is data in the prefab and plays
  on the play's tick without a line of code; the parts are children, each a REN-13 emitter
  (rate 0) with its shape, motion, curves, trail or lighting.
- The parts' `ParticleBursts` in the file are the bursts of one play, each `tick` read as a
  delay in ticks after the play (the explosion's smoke starts 4 ticks after its fire). The
  script copies them into `self.state.effect` at `start`, empties the components and adds them
  back from the current tick at each play. The parts are switched off (`Inactive`) in the file
  and switched on by the first play, so a copy never draws its templates (a spawned copy's
  script runs only on the next tick).
- Without `keep` a copy removes itself (`engine.destroy(self, life)`) once its last particle is
  gone; `life` is worked out from the bursts, lifetimes and trails. With `keep` it stays and
  plays again on the message `effect.play`; bursts whose particles are all gone are dropped at
  each play and at most the newest 32 (the renderer's `MAX_BURSTS`) are kept, so a kept effect
  stays small however often it plays. `count` scales every burst's particle count.
- Sounds are made by `sfx_make` (AUD-5) into `scenes/kits/effects/sfx/`, with its licence
  record `asset.json` (origin `made`, CC0, recipe, seed and knobs): hit flash `hit`, dust
  `footstep` (pitch 0.7, length 1.4), sparks `laser` (pitch 2, length 0.6), smoke `land`
  (pitch 0.5, length 2), explosion `explosion`, sparkle `coin` (pitch 1.5). Cue volumes
  (0.45 to 0.7) keep the six together under clipping on the contact sheet.
- Proof: the contact sheet scene spawns the six on six pads at ticks chosen so all show at
  tick 60, the reference image's tick (640x360, labelled); particles are computed from game time
  alone, so the same tick draws the same picture.

## The four focuses

- Modularity: scripts, prefabs and made sounds only; the engine is not changed. Another kit or
  a game plays an effect by its file name; nothing reaches into another kit.
- Context: an agent needs the one `spawnPrefab` line in `kit.json`; tuning an effect is editing
  plain emitter fields in one prefab file.
- Performance: particles cost no tick time (REN-13). A play is one script call that writes a
  few components; 100 kept effects played every half second cost about 4 ms p50 a tick in a
  debug build, most of it the engine's script turns.
- Graphics: additive glow for flash, fire, sparks and sparkle (with `Bloom`), lit alpha smoke
  and dust, trails on sparks; the contact sheet is the reference image.

## Why not other ways

- Bursts kept in each prefab's `ScriptInit`: a `spawnPrefab` `state` replaces `ScriptInit`
  whole, so a game passing `{keep: true}` would lose them. The bursts stay beside the emitter
  they belong to.
- Template bursts left on, at their small delay ticks: a copy spawned in the first seconds of a
  scene would draw one frame of stray particles before its script starts.
- `engine.playSound` from the script: works, but a cue makes the sound part of the prefab data,
  one place to change it, and `SoundVariants` on the root vary it without code.
- One engine-side effect component: a kit never changes the engine, and REN-13 already gives
  every part an effect needs.

## Streams and the ready effects of REN-13

Added 2026-12-16 (REN-13's pending part "effect prefabs"; the rendering area has no spare
number left, and the choice is the kit's).

- Four more prefabs with the same script: `heal` (one-shot: a rising green ring, motes and a
  glow, sound `power-up` pitch 1.2), and three streams: `fire` (additive flames with soft
  edges, embers, lit soft smoke), `rain` (streaks from a 3 by 3 metre box 3.5 metres up,
  splashes on the ground) and `snow` (flakes of mixed size drifting down from the same box).
- A part with `rate` above 0 and no `ParticleBursts` in the file is a stream. A play switches
  it on and it runs until the message `effect.stop`; `effect.stopped` marks the start of the
  stop. Rate particles are a closed formula of game time, so a stream switched on shows a
  full field at once and one switched off loses every particle at once. The script hides both
  jumps with `ParticleDensity` (decision 0404): the share rises from 0 to 1 over `fade`
  seconds (default 1) and falls back after a stop. The density hash keeps or skips particles
  without moving the others, so the field thickens and thins in place. A play or stop in the
  middle of a fade continues from the share reached.
- A stream copy without `keep` removes itself once it has thinned out; `life` (seconds) stops
  it on its own (thinning starts at `life - fade`). With `keep` it stays, off, for another
  `effect.play`. `count` below 1 thins a stream (it never draws more than tuned).
- The streams carry no sound: the recipes of `sfx_make` are one-shots, and a crackle or rain
  loop needs a looping recipe or a pool sound. A game adds an `AudioSource` with `looping` to
  the root (or a later kit change does).
- Proof: a second contact sheet (`kit-effects-more`, tick 90, 640x360) and a test of every way
  a stream ends (`kit-effects-stop`): a stop message, a timed `life`, and a kept copy stopped
  and played again half way down. The six first prefabs draw as before; their state hashes
  changed only because the script's state has the stream fields.

## Not done

Decals (scorch marks), camera shake and a light flash on the explosion (the cameras kit shakes,
a game adds a light), and looping sounds for the streams. Soft particles came with REN-13
(PR 375); the fire and its smoke use them.
