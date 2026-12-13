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
