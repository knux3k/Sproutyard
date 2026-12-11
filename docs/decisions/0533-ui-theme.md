# 0533: One theme for every widget panel

Date: 2026-12-11. Status: accepted. Roadmap package UI-8. Extends 0200 (panel colours), 0513
(panel fonts), 0524 (screen panels), 0526 (focus ring); uses TWO-2's nine-slice idea.
Focuses: modularity, graphics, token use; performance unaffected without a theme.

## Context

Every `UiPanel` carries its own five colours and text size, so restyling a game meant editing
every panel, and panels could not have rounded corners, images or a focus look of their own.

## Decision

1. Resource `UiTheme`: background, text, widget, hover, accent and focus colours, focus ring
   width and corner radius (both shares of the text size), `text_scale`, `font` (wins over
   `UiFontConfig`), and two nine-slice `UiSkin`s (image, border share of the image, drawn
   thickness) for the panel and for widget fills. With it every panel draws with its values
   instead of its own; without it nothing changes. No field is added to `UiPanel`.
2. It is scene state (saved, hashed), not a player setting: `text_scale` and the font move
   what a pointer lands on, so peers and replays must agree. A per-player high-contrast or
   large-text choice (L10N-A11Y) can set it through the scene, the same for everyone.
3. The runtime keeps the theme it last saw; a changed theme drops cached layouts. Layout and
   drawing use the panel as drawn (`layout::themed`): the theme's colours and the scaled text.
4. Rounded corners come from `builtin:round`, a 64-pixel disc stored as a distance field (new
   built-in image, linear): a fill is nine quads, corners from the disc's quarters, edges and
   middle from its centre lines, so edges stay crisp at any size through the same shader.
   Knobs, radio marks and the scroll thumb are round when the radius is above 0.
5. Image colours: a panel quad whose colour alpha is negative draws its texture's own colours,
   tinted, with alpha `-a` (one branch in `worldquads.wgsl`, after the one sample). Distance
   field quads never have a negative alpha, so every existing quad draws as before. `Image`,
   `Icon` and skins use it.
6. A panel's quads carry an image index; the screen hook and the world hook cut them into one
   drawing per run of quads that share an image (screen: one `ScreenQuads` each, the first
   taking the pointer; world: one `WorldQuads` each, merged by the renderer when neighbours
   share an image), grouped by image within each layer. A panel without images is one run
   with the same quads in the same order as before. World canvases take the runs too.

Not chosen: theme fields on `UiPanel` (changes every scene's hash); a theme component per
panel (styling in many places again); a separate image pipeline for panels (a second pass and
draw order to keep in step with text); rounding by a shader that computes boxes (needs a new
vertex attribute in the public `QuadVertex`).

Every pinned hash and reference stays; `examples/reference/ui-settings.png` and
`ui-settings-theme.png` show one screen in two themes.

## Focuses

Modularity: a game is styled in one place, and a kit's menus take the game's look. Graphics:
rounded fills, skins and images in panels, crisp at any distance. Token use: one resource of
twelve fields. Performance: rounded fills are nine quads instead of one, only with a radius;
one draw per image run.

Not covered: per-panel themes or overrides, gradients, shadows, animated themes, skins on
canvases' plain nodes.
