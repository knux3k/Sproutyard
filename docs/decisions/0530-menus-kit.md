# 0530: Menus kit: one controller script over widget panels

Date: 2026-12-06. Status: accepted (UI-6). Focuses 1 (modularity, custom code), 2 (limited
context), 3 (performance).

## Decision

- The kit `menus` (folder `kits/menus/`, decision 0661's layout) holds 12 screens as
  widget panels, each its own prefab named `menu <screen>` (title, pause, slots, settings,
  video, sound, controls, language, access, confirm, credits, loading), and one controller
  script `menus.ts` on a `WhilePaused` entity. A game adds only the screens it uses; a
  screen that is missing is skipped.
- Widget panels, not plain `UiNode` buttons, so one layout works with a pad (focus ring, 0526),
  a keyboard and a mouse. They draw on the screen through a `UiNode` and scale with
  `ScreenUiScale`; the same prefab can move to a world panel.
- Buttons set actions `menu.*` (UI-10 lets a script read them the tick they are pressed).
  The controller keeps a stack of open screens in `self.state.menus`, so saves and replays
  keep the menu. A dialog (`confirm`) opens on top and is a `UiFocusTrap`.
- Pause is `TimeControl.paused` plus the `pause` panel; the controller and the panels keep
  running while paused (UI-10).
- Settings: a changed slider, toggle or list row is sent as a `SettingsRequest` (decision
  0611), one per tick; a request nobody answers within three ticks (a run with no host) is
  replaced, so a headless test is never blocked. Item ids map to keys in `SETTINGS`.
- Controls: a button whose action is `menu.rebind.<action>` asks `RebindRequest` for that
  action (slot 0, swap on conflict); `menu.rebind_reset` resets all. Labels use `{bind:}`.
- Save slots: `menu.load.<slot>` calls `engine.load`, `menu.save.<slot>` calls `engine.save`;
  rows show `{save:<slot>}` (SCR-7).
- The look is in `theme.ts`; the controller applies it to every `menu *` panel at start.
- Not included: the credits screen shows lines kept in its prefab (a script cannot read
  `credits.json`; an agent copies the lines from `CREDITS.txt`, SHP-8).

## Why

- A menu is the same in every game; a controller of about 200 lines plus prefabs spares an
  agent the layout and focus work, and it has one tested place for pause and quit.
- Panels on the screen already do focus, dialogs and scaling; a second system would not.
