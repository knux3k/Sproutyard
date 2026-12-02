# 0658: Orientation operations

Date: 2026-12-02. Status: accepted. Focuses 2 (context), 3 (performance), modularity.

## Context

`observe_tree` lists every entity, paged, and `observe_query` filters. Nothing summarised, so
an agent in an unknown project paged through hundreds of entities before it knew what was
there. Package AI-3 asks for four answers, each under 2 KB by default.

## Decision

Four read-only operations in one new file, `crates/marionette-agent/src/orient.rs`:

- `project_overview`: scenes with entity counts, scripts (`.ts`, not `.d.ts`), assets by kind
  (count and bytes), input action files, tests, scalar settings of `marionette.json`, and
  problems (files that fail validation, scripts a scene names that are missing, no
  `marionette.json`).
- `scene_summary`: entities grouped by their set of components (biggest first), named
  entities, cameras, light counts, a box around placed positions, scripts in use, resources.
- `scene_find`: by name pattern (`*`, case ignored), component, script path or region; one
  line each, paged, at least one filter required.
- `observe_describe`: for one camera, the entities with a box on screen (nearest first):
  screen rectangle, distance, the share covered by nearer boxes and which entity covers most,
  screen texts, what lies just outside (side and distance), and counts for the rest.

Choices:

1. Every list has a stated length and reports the cut as a count (`more_*`), never silently.
   Sorting is by count then name, or by distance then id, so repeated calls are byte-equal.
2. `observe_describe` uses the editor's picking boxes (the rest-pose bounding box of a model)
   and samples an 8 by 8 grid inside each listed rectangle with rays against the boxes. It
   counts only samples where the entity's own box is under the pixel, so empty corners of a
   rectangle are not read as covered. Cost is bounded by the list length (default 10), not
   by the entity count. It needs the `editor` feature (on by default) and no GPU.
3. Rectangles cut edges at the camera's near plane, so a floor under the camera still reports
   the area it fills.
4. Copies of one prefab collapse to one line only after CORE-4 lands; until then, entities
   with the same component set share a line already.
5. Positions are as stored (a child's is local), stated in the output schema.

## Consequences

- Four operations are added; the reference docs are regenerated.
- Bytes: all four stay under 2,048 on the showcase scene and on a 10,000-entity scene (tests).
- Four focuses: context (the point), performance (a 10,000-entity scene answers in about a
  second in a debug build, nothing per tick), modularity (one file, one line in `lib.rs`),
  graphics (not touched).
- Not measured: whether a fresh agent finds its way faster; that is AI-1.
