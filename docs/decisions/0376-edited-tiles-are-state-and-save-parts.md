# 0376: Edited tiles are simulation state, kept as edit strings, saved one part per tile

Date: 2026-12-10. Status: accepted (package WLD-9). Focuses 2 (limited context), 3
(performance).

## Context

WLD-9 asks that edited tiles be simulation state, that the state hash take in edited tiles
only, and that a save write only tiles whose version changed (SHP-10's parts, decision
0623). A tile that unloads must give its bytes back when it loads again.

## Options

1. Write edited tiles into the tile folder at unload: the scene's source changes under a
   running game, and two machines would race on the same files.
2. Keep unloaded edited tiles' grids in memory: 790 KB a tile however small the edit.
3. Keep each edited tile's edits as WLD-3's block strings (skips and differences against
   the tile's source) in `TerrainTiles.edited`, loaded or not.

## Decision

Option 3. `edited` holds `{ x, z, blocks }` per edited tile in (x, z) order, rewritten only
for the blocks a stroke touched. A tile whose blocks all return to the source leaves the
list. Loading a tile decodes its strings on top of its file or noise. The state hash sees
the component, so it takes in edited tiles only. The terrain module registers part
functions: each edited tile is the part `<entity>_<x>_<z>` (its strings joined by newlines),
so a save after one dig writes one tile and a manifest. Each loaded tile reports its edit
count (version) and a content hash in `terrain_tiles_info`.

## Consequences

- Memory for edits grows with what was dug, not with tiles visited.
- Edit strings have no save version of their own: a part is joined back unchanged.
- A game that digs everywhere grows `edited` with every tile it touched; tiles written
  back to files are a tool's job (`terrain_tiles_create` with `heights` cuts an image).
