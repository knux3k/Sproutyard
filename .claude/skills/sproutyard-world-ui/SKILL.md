---
name: sproutyard-world-ui
description: Put panels, buttons, sliders, lists and text in the 3D world (VR menus, wrist panels) with `UiPanel` and `UiContent`, driven by pointers or touch. Use when UI must live in the scene, not on the screen.
---

# Widget panels (world and screen)

In the default build (feature `ui3d`; a lean game leaves it out). Plain `UiNode` rects and
text stay for HUDs.

## A panel is one entity

`UiPanel` (size in meters, `columns`, `padding`, `text_size`, colors, `face`, `max_distance`,
`interactive`) plus `UiContent` (a list of UiItem: `id`, `span`, `height`, `widget`). Widgets:
Label, Button (sets input `action`), Toggle, Slider, Progress, List, Spacer.
Items flow left to right across the columns, then down. Values (slider, toggle, list
selection, scroll) live in the item, so they are saved, hashed and replayed.

Place it with `Transform` (centre, front faces local +Z). `face`: Fixed, Yaw (upright,
turns toward the viewer) or `Camera`. `UiAnchor` follows another entity by SceneRef
(`relative` to its axes, `smoothing` seconds of lag), e.g. a panel on a wrist or in front of
the head.

## The same panel on the screen

Add a `UiNode` to a panel entity (no `Transform` needed): it is drawn on the screen with the
same layout, widgets and values, scaled to fit the node whole and centred (decision 0524).
`UiClip`, `UiRotate`, `layer` and the UI scales work as for any node. Mouse presses, drags
and the wheel arrive as the recorded `ui.screen.*` actions, so they replay (0525). Agents
press it with `ui3d_point` `screen: {node, at: [x, y] panel meters, pressed}`.
The engine repository has an example scene, `ui-panels`. Pad or keyboard menus with a
focus ring, dialogs and tabs: page `focus.md`. Fades, bars over entities,
slots, tooltips: page `motion.md`. Score and health text, widgets bound to game values,
menu previews: page `hud.md`.

## A screen menu in the world: `UiCanvas`

Give an entity `UiCanvas` (`size` in meters, `pixels` it stands for, `max_distance`,
`interactive`) and a `Transform`, then add `UiOnCanvas { canvas: <its scene id> }` to screen UI
nodes (`UiNode` + `UiRect`/`UiText`/`UiClip`/`UiButton`). They are laid out in the canvas's
pixels, drawn on it in the world, skipped by the screen and the mouse, and a pointer press
clicks the top-most `UiButton` under it (sets its action). Images are not drawn there yet.
Use it to show an existing HUD or menu in VR without a second layout.

## Size

`text_size` is the letter height in meters. 0.03 to 0.04 reads comfortably at 0.6 m. The text
is a distance field, so it stays sharp at any size, distance and angle; at about 1 pixel per
letter it is unreadable whatever the renderer does, so check the size against distance.

## Fonts

Without setup the small built-in font is used (capitals only). For a real font set the
resource `UiFontConfig` `font` to a TrueType or OpenType file relative to the scene (its
license is yours to check). Characters outside Latin-1 and a few symbols show as `?`.

## Input: the pointer hook

Any source writes UiPointers each tick: a ray (`origin`, `direction`, `pressed`, `scroll`)
or a touch (fingertip `origin`; pushing within 1 cm of the panel presses). The module hits
the nearest interactive panel's front, changes widget values and fills UiEvents
(Click, Toggle, Slide, Select, Scroll) for the tick. A slider keeps following a held
pointer after it leaves the panel. Controller lasers: `UiRay` (`pointer` id, `press` and
`scroll` actions) on an `XrTracked` aim entity points along its -Z (decision 0729). Nothing depends on a headset: a mouse ray from the camera,
a script or an operation works the same.

## Check without a screen

- `sproutyard op ui3d_panels '{"session":"s1"}'` lists items and their rectangles.
- `ui3d_point` sets pointers, steps, and returns the events: press in one call, release in
  the next to click.
- `sproutyard screenshot` shows the panel; `overflow: true` in `ui3d_panels` means content
  below the panel edge is not drawn: make the panel taller or use a List. `on_screen` says
  which panels have a `UiNode`.

## Traps

- Seen from behind, a panel is not drawn and not hit. Use `face` or turn it.
- Hundreds of panels are cheap when unchanged (layout and mesh are cached); a changing value
  rebuilds only that panel.
