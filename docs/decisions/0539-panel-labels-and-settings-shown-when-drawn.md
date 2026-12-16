# 0539: Panel labels and bound settings are worked out when a panel is drawn

Date: 2026-12-16. Status: accepted (package UI-5, its two pending parts). Focuses 1
(modularity), 2 (token use), 3 (performance).

## Context

Decision 0528 resolved tokens in `UiText` only, because a panel's meshes are cached per
`UiContent` and a label's token would never be looked at again. Decision 0529 kept a player's
setting out of a bound widget, because widget values are saved and hashed and settings differ per
machine. Both left a gap: a settings or pause panel could not show `{state:score}` or
`{t:menu.start}` in its labels, and a bound slider showed the scene's value, not the player's.
L10N-1 (decision 0680) made the first gap matter: translated menus are made of panels.

## Decision

- `UiRuntime::sync_labels(world)` works out, for every panel that is not `Off`, what it shows
  that its scene does not hold: each label, button, toggle, slider, progress, list row, tab,
  option and text-field hint with a `{` is run through `TextLabels::resolve` (every token of
  decisions 0510, 0528, 0680, 0687), and each widget bound with `setting:<key>` takes the
  player's value for that key (a number, or a switch written `on`, `off`, `true` or `false`; a
  choice or a name has no number to show, so the widget keeps its own). The answer is a small
  `Shown` per panel, kept in the runtime and never written to `UiContent`.
- The runtime lays the `Shown` over the live content (a copy) before it looks in its layout and
  mesh cache, so the cache key is the drawn panel: a token that changes, a language switch or a
  setting answered by the host draws again at the next frame, and an unchanged panel hits the
  cache as before. A text the scene changed since the sync is left as the scene has it.
- It runs where a panel is read: at the start of the widget tick, before the screen and world
  draw hooks build quads, and in the agent's `ui_layout`, `ui3d_panels` and `a11y_check`. A
  panel with no `{` and no setting binding costs one scan of its texts and no copy.
- `ui3d_panels` gives each label's and button's words as drawn (at most 120 bytes), so an agent
  can read what a player sees in a language without a screenshot.
- The saved and hashed state is untouched: a world with a language or a setting and one without
  hash the same (tested). `UiBind` is unchanged; a `setting:` binding still writes only through
  `SettingsRequest`, and the first tick still leaves the scene's value alone.

## Rejected

- Writing the resolved text into `UiContent` each tick: it destroys the template and puts a
  per-machine text into the hash.
- A resolver closure inside the cache: it would need the world at every layout call (a dozen call
  sites, some outside a tick). One sync before the reads keeps `layout` and `quads` as they were.
- Showing a choice setting by its index in a list or radio: the label table holds text, not the
  choice's place, so it is left for a later package if a game needs it.

## Cost

A scene without panel tokens or setting bindings: one scan of each panel's texts per draw. A
panel with tokens: one resolve per token text and one copy of its content per layout call.
