# 0556: Fonts, icons and input prompts in the pool

Date: 2026-12-09. Status: accepted (package AST-10). Focuses 1 (modularity), 2 (limited
context), 3 (performance: not touched), 4 (graphics: art a game can use without making it).

## Context

AST-10 asks the CC0 pool to hold fonts, key and pad prompt images and a UI icon set, each
findable by kind with `asset_search`. The pool knew five kinds (`texture`, `model`,
`material`, `sound`, `other`). A prompt sheet filed as `texture` would be found next to brick
walls and grass, and a font as `other` is never checked at all. The pool admits CC0 or public
domain only (decision 0041), so open-font-licence fonts, which the engine embeds as
`builtin:sans` and `builtin:mono` (decision 0520), stay out of it.

## Decision

- Three new pool kinds, added after the existing ones so the order of every other kind is
  unchanged: `font` (one TrueType or OpenType face; the main file must load in the engine's
  text code, `engine_assets::text::check_font`), `icon` (a set of UI icon images) and
  `prompt` (a set of key, mouse or pad prompt images). For `icon` and `prompt` the main file
  is one PNG that decodes; the set keeps every image of the pack folder it came from, so a
  game or INP-1's `{bind:...}` drawing picks the image it needs by file name.
- Like `texture` and `model`, a main file of the new kinds that does not load is refused, not
  kept as a note.
- In a project's own files, `.ttf` and `.otf` are `font`. A PNG in a project stays `texture`:
  the pool record is what says that an image is an icon or a prompt.
- What is in the pool: Kenney's CC0 packs (library already known to the pool): its font pack,
  one asset per face; its input prompts, one asset per device family; its game icons. A pack is
  cut with `include` so the repository holds one resolution of each image.
- No serif or monospaced CC0 face comes from a library the pool trusts today. Games that need
  them use the embedded `builtin:mono` or a font file of their own; adding another library is
  its own change (it must be known to publish under CC0).

## Consequences

`asset_search {"kind": "font"}` (or `icon`, `prompt`) lists them. Older engines refuse a pool
record with a new kind, so the pool's own CI builds the engine's main branch, which is where
the kinds land first.
