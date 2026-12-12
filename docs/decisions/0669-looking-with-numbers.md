# 0669: Looking with numbers

Date: 2026-12-12. Status: accepted (package AI-10). Focuses 2 (limited context) first, 4
(graphics) second, also 1 (modularity) and 3 (performance).

## Decision

- `observe_look` (read-only, any world target: session, or scene with seed, ticks and input)
  draws one view (default 640x360) and answers numbers, not a picture: `brightness` (mean and
  spread of relative luminance), `clipped` (shares of near-black and near-white pixels),
  `colours` (the five main colours as hex and share), `entities` (pixels, screen rectangle and
  contrast against their surroundings, nearest first, paged by `offset` and `limit`, default 6),
  `texts` (UI text pixel height and contrast) and `warnings`. With `reference` (a PNG in the
  project) it also answers `changed`: passed, share and mean of changed pixels, and up to eight
  changed regions as rectangles (`more` counts the rest). A full default answer stays under
  2 KB (unit test).
- Warning codes, in `observe_look::codes` and so in `surface.txt`: `look.black_frame`,
  `look.blown_out`, `look.flat_colour`, `look.tiny_object`, `look.text_too_small`,
  `look.low_contrast`. A warning gives the code, the entity (if any), the value and the limit.
  The limits have defaults (black share 0.95, white share 0.25, one colour 0.99, an object 64
  pixels, object contrast 1.25, text 12 pixels, text contrast 4.5 as in WCAG AA); `limits`
  changes any of them by name, and an unknown name is `agent.bad_input`. `look.flat_colour` is
  raised only when nothing else explains the frame (no black or blown-out warning, no entity,
  no text).
- The sheet is not a new operation: `observe_screenshot` takes `views` (camera, debug view and
  tick per tile, at most 16, each of `size`, default 320x180) and `columns`, and writes one PNG
  with each tile labelled `<view> c<camera> t<tick>`. The answer lists the labels in `tiles`.
  Tiles are drawn in tick order; a scene target steps forward, a session is never stepped.
- Pixels per entity come from an id picture: the same frame drawn again in the base colour
  debug view with every mesh's material replaced by an id colour (no emission, tint or custom
  shader), sprites drawn plain white tinted by their id, and the sky, UI, particles, decals,
  water, fog, shadows and post effects off. 512 colours, with channel levels far enough apart to
  survive sRGB rounding; the 512 entities nearest the camera get one and the rest are counted as
  `uncounted`. The id picture is always drawn without MSAA, so no edge pixel blends two colours
  into a third; the lit picture defaults to MSAA 4, as screenshots do, so a screenshot taken
  with defaults is a fair `reference`.
- Contrast is the WCAG ratio of relative luminance: an entity against a 4-pixel ring around its
  rectangle, a text's colour against the pixels in its node that are not ink.
- The comparison is `engine_render::compare::diff` with `REFERENCE_THRESHOLD`, the same test as
  the scenario image check. Changed pixels are merged on a 16-pixel grid (touching cells,
  corners too) and each region is the tight pixel box, largest first.
- Labels are blitted on the CPU from the built-in bitmap UI font into a dark strip above each
  tile (font pixels doubled for tiles 360 pixels high or more), so a sheet needs no UI pass.
- The skill `sproutyard-light-scene` measures first (`observe_look`, its codes, `reference`)
  and looks second (a sheet).

## Why

- Focus 2: a 640x360 screenshot costs an agent far more than a 2 KB answer, and numbers say
  what a picture leaves to judgement ("97 % of the frame is black", "entity 12 is 40 pixels").
  Rectangles say where a change is without a second picture.
- The core tool listing is under a whole ceiling (decision 0725: 125,000 bytes, 70,000 lean).
  A separate `observe_sheet` and a fully typed output would have taken it to 129,753. With the
  sheet as `views` on the screenshot, comparison as a `reference` input and the nested output
  parts untyped in the schema (each described once in the operation's text), the core listing
  went from 121,285 to 124,475 bytes (lean 66,587 to 68,887) and the `observe` group budget
  from 45,000 to 48,000 (lean 24,000 to 26,000).
- Focus 4: the warnings are the mistakes a lit scene most often has (no light, blown out, an
  object too small to read, text too small or too faint), each checked against a number.
- Focus 3: one extra draw for ids and passes over the pixels; a session's kept renderer is
  reused when its MSAA matches. Nothing touches simulation state, so no hash moves.
- Focus 1: all of it is in `engine-agent` (`observe_look.rs`); no renderer file changed.

## Rejected

- Counting pixels from an object buffer in the renderer: a new renderer output in hot files.
  The id picture uses what the debug views already do.
- Labels drawn with the engine's UI text: another pass per tile, and labels would move with UI
  scale. A CPU blit is exact and the same on every adapter.
- `observe_sheet` as its own operation, as the package text says: it did not fit the ceiling.

## Not done yet

- The pinned sheet hash (`SHEET_SHA256_LAVAPIPE` in `crates/engine-agent/tests/observe_look.rs`)
  is to be filled from a run on the software GPU; the test prints the measured value.
- The GPU paths (id picture, text boxes, sheet) were written without a GPU at hand; CI's
  software GPU is their first run.
- The starter projects' copies of the skill are installed snapshots and were not refreshed;
  `skills_install` refreshes a project.
- The core listing has about 500 bytes left under its ceiling.
