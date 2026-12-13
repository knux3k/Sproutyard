# Captions: sounds as text for players who cannot hear

Captions are presentation (decision 0687): they come from the same sound events the player
hears, differ per machine, and never enter the state hash. Two players, one with captions
on, stay in step.

1. Name the sounds that get a caption in the scene resource `SoundCaptions`:
   `{"entries": [{"sound": "builtin:thud", "key": "sfx.door", "text": "A door slams",
   "importance": 1, "speaker": ""}]}`. `sound` is the name a sound event carries (file,
   `builtin:` or `bank:`). `key` is a string-table key (page `languages.md`); `text` shows when
   the game has no tables. `importance` 0 to 3 sets how long it shows (2 s plus 1 s a step) and
   which line goes first when four lines are full. `speaker` (text or `{t:key}`) puts
   `Name: ` in front of a spoken line.
2. Draw them: a `UiText` with `{captions}` as its text, and, for a panel, a `UiRect` behind it.
   Put `CaptionBox` on the text and on the panel: they are drawn only while a caption shows,
   the text at the player's caption size and the panel at their background opacity. Make the
   area tall enough for four lines at twice the size.
3. From a script, with no sound: `engine.caption("npc.hello", {text, speaker, importance,
   seconds, pan})`. `pan` -1 to 1 gives the direction mark.
4. Rules: a sound too quiet to hear (after its bus and master volume) gets no line; a
   caption already showing is extended, not doubled; a looping sound captions once until its
   entity is stopped; a sound off to one side gets `<` before or `>` after its text.
5. Player settings: `a11y.captions` (off by default), `a11y.caption_size` (0.75 to 2) and
   `a11y.caption_background` (0 to 1, opacity of the panel). Add a `SettingButton` for each.
6. Check: `observe_describe` with `"captions": true` lists the lines showing at that tick as
   a player with captions on would see them (needs `scene` and `ticks`). Text on a world
   canvas (`UiOnCanvas`) is not resized by the player's size.
