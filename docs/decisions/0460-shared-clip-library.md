# 0460: A shared CC0 clip library made from a pool character

Date: 2026-12-13. Status: accepted. Package ANI-5.

## Context

Retargeting needs clips to copy. The CC0 pool has KayKit characters with many clips on one
skeleton, but no file that is only clips, and names that differ per pack (`Walking_A`,
`Jump_Start`). A game or a generated model should get a starting set by one step.

## Decision

- `humanoid-clips.glb`: the KayKit Adventurers knight's skeleton with no mesh, made by a
  tool (`make_clip_library`) from the pool file, byte-identical on every run. Clips, renamed
  to plain lower-case names: `idle`, `walk`, `walk_back`, `run`, `jump`, `fall`, `land`,
  `hit`, `die`, `cheer`, `sit`, `pick_up`, `interact`, plus `wave` (the idle with the right
  arm raised and swinging) and `carry` (the walk with both arms held forward), which the pack
  lacks. IK, hand-slot and scale channels and still translations are left out. In place:
  no root travel.
- Added to the CC0 pool with tags (`animation`, `clips`, `humanoid` and the clip names) so
  `asset_search` finds it; a copy in the engine's examples for tests.
- Names a kit or graph expects are given by `rename` at copy time; the library keeps one
  set of names.

## Focuses

- Modularity: a library is just a humanoid with clips; a game can bring its own.
- Context and tokens: one short list of names to learn.
- Performance: 236 KB for 15 clips; a model takes only the clips it asks for.
- Graphics: clips made by an animator, not by code, except the two composed ones.

## Consequences

- The clips carry one style (KayKit's); other styles come from other libraries.
- `wave` and `carry` are simple compositions; a better source can replace them under the
  same names.
