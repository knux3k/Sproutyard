# 0522: A player's UI scale, and `ui_layout` to check screen UI at any window size

Date: 2026-12-02. Status: accepted. Focuses: graphics and token use; modularity and
performance checked.

## Context

Decision 0322 (`ScreenUiScale`) made screen UI keep its proportions at any window size. UI-2
adds what is left: a player's own size for the interface, and a way for an agent to check a
layout at many window sizes without looking at pictures.

## Decision

1. Resource `UiPlayerScale { scale }`, kept between `UiPlayerScale::MIN` (0.75: 16 px text
   stays 12 px) and `MAX` (2: the usual 200 % of text-size settings); a value that is not a
   number counts as 1. It multiplies the factor of `ScreenUiScale` and works without it.
   It is presentation, filled by the host like `BindingLabels` (decision 0510): never
   registered, saved or hashed, and no system reads it. A windowed run takes `--ui-scale`,
   `screenshot` and `observe_screenshot` take `ui_scale`; SHP-1 stores the player's choice.
2. One function, `marionette_core::ui::screen_factor(scale, player, w, h)`, gives window pixels
   per layout pixel; the renderer, the window's clicks and `ui_layout` all call it. With
   neither resource it returns exactly 1, so such scenes draw and click as before.
3. Operation `ui_layout` (`crates/marionette-agent/src/ui_layout.rs`): for a scene or session
   and up to 8 window sizes (default 1280x720, 1920x1080, 1024x768), every screen node's
   rectangle per size (paged, 12 rows, about 2 KB), its visible part under a `UiClip`, the
   bounds of a turned node, and warnings (12 shown, all counted):
   - `ui.text_overflow`: text whose measured size is larger than its node, measured with
     `observe_text`'s rules in layout pixels, so once for all sizes;
   - `ui.outside_window`: a node's visible part reaches more than half a pixel past an edge;
   - `ui.buttons_overlap`: two buttons whose visible parts (turned shapes, separating axis
     test) overlap by more than half a pixel; a click there takes the upper one.
   It lays out with `screen_factor`, `layout_scaled`, `UiClip::rect_scaled` and
   `UiRotate::turn`, the helpers the renderer uses, so it reports what is drawn.

## Rejected

- A player scale stored in the scene or set from scripts: it would enter saves and hashes
  and differ between lockstep peers.
- Putting the scale into `WindowOptions` only: a screenshot or `ui_layout` could not show it,
  and the click test would need a second path.
- One warning per text and size: overflow does not depend on the window, and repeating it
  per size spends tokens.

## Consequences

A game's options menu needs SHP-1 (settings) to change the scale while running. World
canvases (`UiOnCanvas`) are not scaled by it. Focus 2: one call answers "does it fit"
for many sizes in about 2 KB instead of several screenshots.
