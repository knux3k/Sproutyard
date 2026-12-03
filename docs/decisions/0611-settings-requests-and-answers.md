# 0611: Settings requests, answers and labels

Date: 2026-12-02. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance).

## Context

A game's options screen must change a setting, show its value and learn whether it took,
while settings stay out of the simulation (decision 0610). Rebinding solved the same problem
(decision 0510).

## Decision

- **Asking is simulation**: the registered resource `SettingsRequest {key, value}` (value as
  text: `low`, `0.5`, `true`; an empty key is no request), or the component
  `SettingButton {key, value}` beside a `UiButton`, which sets the request on the tick its
  action is pressed (the highest scene id wins when two are pressed on one tick). No script
  is needed for a plain options screen.
- **The host** (`HostSettings`: the window, `scene_run` with `settings`) reads the request
  before a tick, applies it for the local player only, writes the file and lays the new
  values over the world's unregistered resources.
- **The answer is recorded input**: the direct action `settings.set` for one tick with a
  stable value (1 applied, -1 unknown key, -2 bad value, -3 applied but not saved) and, when
  applied, `settings.value` with the new value as a number (a number itself, a switch 0 or
  1, a choice its place in the list). The settings module empties the request on the tick
  the answer arrives, so a replay empties it on the same tick without any host.
- **Showing values**: `{setting:<key>}` in any `UiText` (screen and world canvases) is drawn
  from the unregistered core resource `SettingLabels`, filled by the host, beside the
  `{bind:<action>}` tokens. No system reads it.

## Consequences

- A lockstep peer sees only recorded answers; each player keeps their own settings.
- A replay of a run that changed quality gives the same hash with or without a settings file.
- Settings changed by an operation while a window runs are seen at its next start.
