# Access: checks and colour filters

Options for players with less sight, a pad or a small screen are presentation (decision 0688):
they never enter the state hash, so players with different options stay in step.

## Check a game: `a11y_check`

`a11y_check {scene, sizes?, run_ticks?}` reads the screen UI (every menu page, shown or not) at
a small window (960x540) and a handheld one (1280x800), and returns warnings with codes:

| Code | Meaning |
| --- | --- |
| `a11y.low_contrast` | text under 4.5 to 1 on what it sits on (3 to 1 from 24 px); panels: on rest, hover and pressed fills |
| `a11y.text_small` | text under 2% of the window height (12 px at least) |
| `a11y.target_small` | a button or control under 24 px on a side |
| `a11y.colour_only` | two fills of one size told apart by hue alone (same to someone with a colour blindness) |
| `a11y.pad_unreachable` | a control a pad cannot reach (no `UiNavigation`, or no path by focus) |
| `a11y.pad_order` | a `UiFocusLinks` link that goes against its direction |
| `a11y.flash` | more than 3 flashes in a second of a run (`run_ticks`, a `scene` target with `input`) |

Fix a warning in the scene, run it again; none left is the goal.

## See as a player sees: `a11y_view`

`a11y_view {scene, filter}` writes a PNG as `protanopia`, `deuteranopia`, `tritanopia` or
`greyscale` shows it. Use it where colour carries meaning (teams, health, pickups).

## Player options (settings keys)

`a11y.color_filter` (`off`, `protanopia`, `deuteranopia`, `tritanopia`, `greyscale`; corrects
the 3D world), `a11y.high_contrast` (widget panels in black, white, yellow focus; layouts do not
move), `a11y.shake` and `a11y.flashes` (0 to 1) and `a11y.reduce_motion`. Offer them on a
settings screen with `SettingButton`s; see `settings.md`.

## Captions: sounds as text

Captions (decision 0687) come from the same sound events the player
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
