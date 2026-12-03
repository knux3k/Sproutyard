# 0524: One widget model for the screen and the world

Date: 2026-12-03. Status: accepted. Focuses: modularity and graphics; token use and
performance checked.

## Context

Labels, buttons, toggles, sliders, bars and lists existed only as panels in the 3D world
(`UiPanel` + `UiContent`, decision 0200), in a module that was off by default. A screen menu
was hand-placed rectangles. Roadmap package UI-3 asks for one widget model on both.

## Decision

1. A panel entity with a core `UiNode` is a screen panel; without one it is a world panel
   placed by its `Transform`, as before. Same components, same `layout::compute`, in the
   same panel units. On the screen the panel is scaled by one factor to fit its node whole
   and centred (`marionette_core::ui_screen::fit`), so text keeps its shape in a node of
   another aspect. `UiClip`, `UiRotate`, `ScreenUiScale`, `UiPlayerScale` and
   `ScreenUiCutoff` apply as to any screen node. `UiFace` and `UiAnchor` do not (a node
   places it).
2. Drawing goes through a new core hook, `ScreenDrawHooks` (`marionette-core/src/ui_screen.rs`):
   a module returns `ScreenQuads` (node, clip, turn, image, units, quads); the renderer draws
   them in screen UI order (layer, then scene id) as `UiLook::Quads`, with the distance-field
   shader of world quads in a pass of its own (`marionette-render/src/screen_quads.rs`). The
   panel's text is the same glyph quads from the same atlas as in the world. The core knows no
   widget types, so other modules can draw on the screen the same way.
3. The widget module is in the default build of `marionette-agent` and `marionette-cli`
   (feature `ui3d` stays, so a game leaves it out with `default-features = false`). Its tick
   returns at once in a scene with no panels, canvases or pointers, checked on archetypes before
   any query so it allocates nothing (the script budgets caught 64 allocations per tick), and leaves the empty event list
   in place, so other scenes pay nothing measurable and hash as before (drift hash unchanged).
4. Proof: `examples/ui-panels.scene.json` holds the same panel in the world and on the
   screen; `examples/reference/ui-panels.png`; tests in `crates/marionette-ui3d/tests/screen.rs`
   pin the rectangles and check that both draw the same quads.

## Rejected

- Converting a screen panel into `UiRect` and `UiText` draws: its text would be measured with
  the screen fonts (UI-1) while its layout used the panel font, so wrapping could differ
  between screen and world.
- New screen widget components beside the world ones: two models to keep alike, against the
  area rule "do not add a widget to only one of them".
- Stretching the panel to the node on each axis: text would squash.

## Consequences

A panel on a world canvas (`UiNode` + `UiOnCanvas`) is drawn nowhere yet; a world panel is
the way to put widgets in the world. Screen panel colours go through the screen UI path, so
they are not tone mapped like the world panel beside them (the reference image shows both).
World panel text still uses the panel atlas, not UI-1's screen fonts.
