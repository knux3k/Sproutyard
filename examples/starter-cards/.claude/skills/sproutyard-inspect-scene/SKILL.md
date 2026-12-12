---
name: sproutyard-inspect-scene
description: See a scene as the editor shows it (`editor_view`), what is at a pixel and an entity's components. Use when asked what is on screen or where an object is, or for a free-camera view.
---

# Inspect a scene through the editor view

`sproutyard edit <scene>` is the window a person uses: fly with the right mouse button and
WASD, click to select, panels on both sides. An agent has no screen, so it uses the operation
`editor_view`, which draws the same picture offscreen and answers the same questions.
Both need the `editor` cargo feature (on by default).

## Steps

0. Numbers first, each under 2 KB: `project_overview` (the folder), `scene_summary`
   (counts, cameras, lights, scripts), `scene_find` (by `name` pattern, `component`, `script`
   or `region`) and `observe_describe` (what the camera shows: rectangles, distance, share
   hidden, screen texts, what lies just outside). Take a picture only for what they cannot say.
   When something does not show, move, collide, sound, take clicks or animate, ask
   `observe_explain` (`id`, `question`: `visible`, `moving`, `colliding`, `audible`,
   `clickable`, `animating`): the facts that decide it, the first failing one as `cause`,
   and a `fix`. `scene_validate` warnings (stable codes) catch the same mistakes before a run.
1. Picture from the scene's camera, with an entity selected:
   `sproutyard op editor_view '{"scene": "scenes/main.scene.json", "select": 3}'`.
   The PNG goes to `.sproutyard/screenshots/<name>-editor.png` (the only place allowed in
   read-only mode); look at it before describing it.
2. What is at a pixel (y down, same `size` as the image, default 1280x720): add
   `"pick": [[640, 360]], "image": false`. Each pick lists entities nearest first; clicking
   in the window cycles through the same list.
3. A free camera: `"eye": [6, 4, 8], "look_at": [0, 0.5, 0]`. To fit the selection (or the
   whole scene when nothing is selected) add `"frame": true`; the output's `camera` is where
   it ended up, reusable as `eye`.
4. Components of the selected entity come back under `selected`. For many entities use
   `observe_query` instead of one call each.
5. A live session works too: pass `session` instead of `scene` (the editor views a copy; the
   session is not changed).

6. Which box is entity 41, where is a collider, what path is an agent walking: add `debug`
   and `labels` to `observe_screenshot` (or `editor_view`). `"debug": ["colliders", "nav"]`
   draws layers (`colliders`, `triggers`, `contacts`, `joints`, `velocity`, `nav`, `lights`,
   `cameras`, `bounds`, `names`, `ids`, `sounds`, `script`; an unknown name lists the known
   ones). `"labels": true` writes each visible entity's id and returns `labels` `{id, name,
   rect}` a page at a time (`labels_cursor`, `labels_limit`; overlapping labels are skipped
   and counted). A shape inside a solid model is hidden by it. Scripts add their own with `engine.debug.line`, `box`,
   `sphere`, `text`, shown by layer `script`.

## Traps

- Models are picked by their bounding box, so a pick near a model's edge can hit it in empty
  space. Check with a second pick or by framing it.
- Entities with no model or sprite (cameras, lights, spawn points) are small markers: pick
  within 10 pixels of them.
- `"panels": false` and `"grid": false` give a clean picture for a person; the panels cover
  both sides of a 1280-wide image.
- Edits in the window (arrow keys move, Ctrl+D copies, Del deletes, Ctrl+Z undoes) are
  written to the scene file through `component_set`, `entity_create` and `entity_delete`.
  From an agent, call those operations directly; the window is for the person.
- Opening `sproutyard edit` on someone's screen needs their OK.
