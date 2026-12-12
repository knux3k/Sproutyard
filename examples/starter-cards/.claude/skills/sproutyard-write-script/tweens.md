# Easing, tweens and curves

`engine.tween(entity, "Tint.a", 0, 0.5, { ease: "QuadOut" })` eases a number (`f32`) field
of one of the entity's components to a target over seconds, from its value now. The path is
a component, then dotted fields: `"Transform.translation.y"`. Options: `from`, `ease`,
`delay` (seconds), `repeat` (extra plays; the number Infinity never ends), `yoyo` (every second play
runs backwards). A new tween on the same path replaces the old one.

It adds an entry to the entity's `Tweens` component, so a scene can start one too (`path`,
`from`, `to`, `start` tick, `length` ticks, `ease`, `repeat`, `forever`, `yoyo`). Each tick
the engine writes the value from the entry's own numbers (nothing accumulates), in game time:
a paused game freezes it, and a saved game continues exactly. After the last write the entry
is removed and a `tween_done` event follows (`entity`, detail `path`). An entry that cannot
write (no such component or field, not an `f32`) is removed with a `tween_failed` event whose
detail has a `code` (`tween.unknown_component`, `tween.no_component`, `tween.no_field`,
`tween.not_a_number`, `tween.bad_path`).

Easings: `"Linear"`, or a family (Quad, Cubic, Back, Bounce, Elastic) followed by In, Out or
InOut, as in `"QuadInOut"`. `engine.ease(name, t)` gives the eased progress for `t` from 0 to 1;
back and elastic overshoot between 0 and 1.

`engine.curve([{ t: 0, v: 0 }, { t: 1, v: 5, mode: "cubic" }]).at(0.5)` samples keys. A
key's `mode` says how it reaches the next key: `step`, `linear` (default) or `cubic` (smooth,
slopes from the neighbouring keys). Times must increase; before the first key and after the
last the value holds.

Check: `observe_events` with kind `tween_done`; run twice with one seed, the hashes match.
