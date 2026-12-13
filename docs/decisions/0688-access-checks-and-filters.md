# 0688: Access checks and filters

Date: 2026-12-13. Status: accepted (A11Y-2). Focuses 1 (modularity), 2 (limited context),
3 (performance), 4 (graphics).

## Decision

- The player's options are the unregistered resource `AccessOptions` (`engine-core`,
  `access.rs`): `filter`, `simulate`, `high_contrast`, `shake`, `flashes`, `reduce_motion`.
  The host fills it from the built-in settings keys `a11y.color_filter`, `a11y.high_contrast`,
  `a11y.shake` and `a11y.flashes` (with the existing `a11y.reduce_motion`) and removes it at
  the defaults. Nothing in the simulation reads it, so no option changes a hash.
- Colour filters are 3x3 matrices on linear colour. `simulate` is Machado et al. (2009) at full
  severity. A player's filter is the correction `I + S(I - M)`: what the simulation loses is
  shifted into channels that are kept (red and green error into the other two, blue error into
  red and green). `greyscale` is luminance. The filter is the last step of the post effects
  pass (`FX_FILTER`), so a frame with a filter takes the post path and a frame without one
  takes the old path (`off` draws the same pixels as no option).
- The filter covers what is drawn in the HDR pass (the 3D world). Sprites and screen UI are
  drawn after that pass and are not filtered; for them the checks (contrast, colour alone) are
  the tool. The debug view `a11y_view` is different: it draws an ordinary screenshot and puts
  every pixel through the simulation matrix, so it shows UI too, and a test holds it to the
  GPU simulation (flat areas within 3 levels).
- High contrast is a colour override of the widget theme: `UiTheme::high_contrast` takes the
  scene's theme (or the default) and replaces its colours and drops its images, never its text
  scale, so layouts and clicks do not move. The colours are `HIGH_CONTRAST`: every text on every
  fill at 7 to 1 or better.
- `a11y_check` (new file `engine-agent/src/a11y.rs`) works from what the renderer extracts and
  the widget layout, not from pictures: contrast is the text colour against the topmost fill
  under it; text size and target size are measured at each window size with the renderer's own
  scale (`screen_factor`); colour alone is two bare fills of one size whose colours meet under
  protanopia, deuteranopia or tritanopia (distinct to 0.2 in sRGB, within 0.08 under the
  simulation, lightness under 1.5 to 1); flashes are counted over a run drawn at 96x54 from the
  mean luminance of each tick (change of 0.1 and back, darker side under 0.8, more than three in
  a second); pad checks walk the focus graph with the focus tick's own `neighbour` rule
  (`engine-ui3d`, `focus_walk.rs`) and compare explicit `UiFocusLinks` with their direction.
- Limits: the small window is 960x540 and the handheld 1280x800; text is at least 2% of the
  window height and 12 px; targets at least 24 px (WCAG 2.2, 2.5.8). Panels count every page,
  shown or not.

## Not done here

- Scales for shake and flashes that kits respect. The kits move the camera and tint a
  screen inside the simulation (a shake is part of the camera's `Transform`), so scaling it
  by a per-player option needs the kits to put it apart from the state first; that changes
  their pinned hashes and images. The keys and `AccessOptions.shake` and `flashes` exist for
  that work. See "Open question (A11Y-2)" in `roadmap/l10n-a11y.md`.
- Text on the hover and pressed fills of the menus kit is under 4.5 to 1 (3.0 and 1.3);
  `a11y_check` says so. Changing those colours changes the kit's pinned images.

## Why

- A check an agent can run and read in 2 KB beats a picture it has to judge. Every code has a
  fixture that raises it alone.
- Presentation options keep lockstep peers in step and replays exact.
