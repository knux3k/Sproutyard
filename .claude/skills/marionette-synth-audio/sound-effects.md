# Sound effects without assets (`sfx_make`)

Common game sounds are recipes of the synth (decision 0501), so a game has sound with no
asset search.

`marionette op sfx_make '{"recipe":"coin"}'` (or `"all"`) writes `assets/sfx/coin.wav` and lists
it in `assets/sfx/asset.json` (a licence record, origin `made`, CC0-1.0, with the recipe, seed
and knobs; the packager's credits read it). The answer gives `seconds`, `peak`, `rms` and
`clipped` per file: check those, not your ears.

Recipes: `coin`, `jump`, `land`, `hit`, `hurt`, `explosion`, `laser`, `click`, `hover`,
`power-up`, `door`, `footstep`, `error`, `win`, `lose`. Each is under 1.3 s.

Knobs: `seed` (the same seed gives the same sound; another seed changes pitch, timing and
noise a few percent, so a footstep can vary), `pitch` (multiplier, 0.25 to 4), `length`
(multiplier, 0.5 to 2, at most 2.5 s), `level` (peak, default 0.8, at most 0.99, so nothing
clips), `dir` and `name` (one recipe).

Play one from a script with `engine.playSound("../assets/sfx/coin.wav")` (the path starts at
the scene's folder), or from an `AudioSource` or `SoundCues`. For variety, make several seeds
and list them in `SoundVariants.sounds`.

Starter games (`game_make`) already have them: `assets/sfx/`, a `sfx` map from event to file in
the script's CONFIG, and the script's `announce(kind, detail)` plays the sound where it emits
the event. Change a sound by running `sfx_make` over the file, or remap an event in CONFIG.
