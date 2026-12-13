# 0687: Captions

Date: 2026-12-13. Status: accepted (A11Y-1). Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

## Decision

- Captions are presentation. The scene says which sounds get one; the player's machine
  decides whether and how they show. Nothing here enters the state hash, and a scene without
  the new resource and nodes runs, hashes and draws as before.
- Scene data, all new and optional (no field was added to an existing type): the resource
  `SoundCaptions { entries }` (each entry: `sound`, `key`, `text`, `importance` 0 to 3,
  `speaker`) and the marker component `CaptionBox`. A scene draws captions with a `UiText`
  whose text is the token `{captions}`; `CaptionBox` on that text and on the panel behind it
  makes the player's size and background apply and hides both while no caption shows.
- Sounds are matched by the name a `sound` event carries, so the one table covers an
  `AudioSource` trigger, a cue, `engine.playSound` and `playSound` from Rust alike. The
  table is a resource, not a field of `AudioSource`, because a sound is named in many places
  and because a field would change every scene's hash.
- A caption with no sound is the event `caption_request` (script `engine.caption`, Rust
  `post_caption`): key, fallback text, speaker, importance, seconds (0 to 30) and pan.
- The host builds the lines: `engine_core::captions::update` reads the new events of the log
  (from the absolute position it read to last) before each tick and keeps `CaptionBoard`, an
  unregistered resource. It lives in `engine-core` beside the tokens, so the audio crate and
  the settings host stay independent; the settings host calls it from `poll`.
- Rules, in code: a sound whose gain times its bus and master volume is under 0.02 gets no
  line; a line already showing is extended, never doubled; a looping sound captions once
  until `sound_stop` for its entity; a pan beyond 0.35 puts `<` before or `>` after the text
  (the sound event has a pan, not a direction behind; "behind" is not marked); at most four
  lines, and the least important, then the oldest, go first; a line shows 2 s plus 1 s per
  importance step. A restored (rewound) world starts the board again.
- Text: with string tables (decision 0680) a line is `{t:key}`, resolved at draw, so a
  language switch changes it at once; without tables it is the entry's `text`, else the key.
- Player settings (new built-in keys): `a11y.captions` (off), `a11y.caption_size` (0.75 to 2),
  `a11y.caption_background` (0 to 1, the panel's opacity, replacing its own alpha). Off
  removes the board, so nothing is drawn.
- The renderer's extraction reads the board once per frame (`captions::Look`), scales the
  text and sets the panel alpha of `CaptionBox` nodes; nodes inside the caption area are
  skipped while nothing shows. Text on a world canvas is not scaled.
- `observe_describe` takes `captions: true` and lists the lines a player with captions on
  would see at the run's last tick (and draws them into `texts`).

## Why

- The event log already records every sound with gain and pan; a caption is a second reading
  of it, so no audio code changed and no sound is slowed.
- A resource keyed by sound name needs no new field and no per-entity cost; a game lists
  only the sounds that matter.
- Keeping the board out of the simulation lets two peers with different choices stay in step
  and keeps rollback and replay exact.

## Cost on the four focuses

- Modularity: one new file in the core (`captions.rs`), one call in the settings host, one
  hook in extraction. The audio crate is untouched.
- Context: a section of the skill page `access.md`; the settings page names the three keys.
- Performance: nothing runs with captions off (the board is absent). On, the host reads only
  the events since its last read, a table lookup per sound event (at most 256 entries) and
  at most four lines; extraction does one component lookup per UI node.
- Graphics: no new draw path; two reference images (normal and large text).

## Not done

- A person listening or reading on a window (OWN-4); text on world canvases; captions for
  music layers (they log no `sound` events for a table entry unless named); direction behind
  the listener.
