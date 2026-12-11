# 0632: `observe_screenshot` and `editor_view` take `debug` and `labels`

Date: 2026-12-10. Status: accepted. Focuses 2 (limited context), 4 (graphics).

## Context

A picture of boxes does not name them. Labels must be readable by an agent as data too, not
only as pixels, and an answer must stay under 2 KB.

## Decision

- `debug: ["colliders", "nav", ...]` names layers (`debug_layers` lists them); an unknown name
  is refused with the known names. Shapes are added to a copy of the frame's quads; text
  shapes become screen UI text at the projected point.
- `labels: true` draws the scene id at each visible entity and returns `labels`: the first
  page (default 12) of `{ id, name, rect }` (the label's pixel rectangle), `total`,
  `skipped` (labels that would overlap an earlier one, which are not drawn) and a `cursor`
  for the next page (`labels_cursor`, `labels_limit`). Entities are taken in id order, so the
  same scene gives the same labels.
- Text uses the bitmap font at 8 px (16 px from 720 px high), the editor's choice.
- Not changed: `overlay.rs` (the editor workstream's file). The editor window shows the same
  layers later through the same functions.
