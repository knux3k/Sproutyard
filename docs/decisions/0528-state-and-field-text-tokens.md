# 0528: Text tokens that read the game

Date: 2026-12-11. Status: accepted. Roadmap package UI-5. Focuses: modularity; token use and
performance unaffected; graphics unaffected.

## Context

A HUD shows a score, a health value, a level. Until now `UiText` could show only host values
(`{bind:..}`, `{setting:..}`, `{save:..}`), so every number needed a script that rewrote the
text each tick. The area rules say text shows what differs per machine through tokens resolved
at draw time. Game values are simulation state, so reading them at draw time is also safe, as
long as drawing never writes.

## Decision

1. `{state:<key>}` is the `GameState` value (decision 0348). A string draws as is, a number as
   a number, a switch as `true` or `false`, anything else as compact JSON.
2. `{c:<entity>.<Component>.<field>}` is one number or switch of a component. `<entity>` is a
   scene id or a name (the lowest id wins on a shared name); `<field>` may be a path
   (`translation.y`). Numbers, whole numbers and switches (0 or 1) are readable.
3. Either takes a number format after `|`: zeros with at most one point. The zeros before the
   point are the least number of digits (`{state:score|000000}` is `000042`), those after it
   the places kept (`{c:7.Health.value|0.0}` is `87.5`). No format draws a whole number plain
   and others with the shortest `f32` text. A format that is not zeros is ignored.
4. A token that finds nothing (an unset key, an unknown entity or field, a type that is not a
   number) is drawn as written, like `{bind:..}`, and is never an error at draw time.
5. Component reads go through `ComponentRead`, a table of function pointers beside
   `ComponentAccess`, filled by `Registry::init_world`, never registered, saved or hashed.
   The word `fields` (crate `engine-core`) holds the lookup so `UiBind` uses the same rules.
6. Resolved text is drawn, not stored: a scene without tokens draws the same pixels, and no
   system reads the result.
7. Scope: `UiText` of screen nodes and of nodes on world canvases. The labels of widgets in a
   `UiContent` panel are not resolved yet (their meshes are cached per value); the status
   line of UI-5 names this as the pending part.

## Focuses

Modularity: one resolver for every host and simulation token; a game adds no code. Performance:
a text without `{` costs one search; `{c:..}` scans the entities once per token and frame, so
a HUD with a few such tokens costs microseconds, and a scene of tens of thousands of entities
should prefer `{state:..}` written by one script. Measured in the proof of UI-5.
