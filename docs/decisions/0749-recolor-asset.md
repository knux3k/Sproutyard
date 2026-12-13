# 0749: A free recolor operation for existing art

Date: 2026-12-13. Status: accepted (not a roadmap package; the next free number after the
roadmap's blocks). Focuses 1 (modularity), 2 (limited context), 4 (graphics).

## Context

A trial that made a game from the docs alone, with no paid art, could not give its placeholders
or CC0 sprites and models the colors the idea needed, and ended with plain colored dots.
Generation costs money and a provider; the other steps of the asset lookup order had nothing
for a color change.

## Options

1. Tell agents to regenerate art in the right color (spends, needs a provider).
2. One operation, `recolor_asset`, that rewrites a PNG's pixels or a glTF's material factors by
   hue, saturation, value, one target color or exact swaps.
3. A shader tint at draw time (no file change, but the saved art stays wrong and every
   draw pays).

## Decision

Option 2. The operation is `recolor_asset` in its own group `recolor`, so the core MCP listing
(near its 128,000 B ceiling) is unchanged. PNG pixels change as stored (sRGB bytes, alpha
untouched); glTF factors are linear, so they pass through sRGB. A material with a color texture
is counted and reported, not guessed at. The skill page `sproutyard-find-assets/recolor.md`
documents it, tried before generation.

## Consequences

The new skill page adds one `resources/list` entry (about 130 bytes), which takes that listing
to 17,074 bytes, past its 17,000 ceiling; the ceiling is raised to 17,500 here, and the
find-assets resource budget to 1,000. The page cannot go into `SKILL.md`, which has 160 bytes
left of its 4,000.


Colors are free to change and the result is a normal file (license unchanged, nothing to keep
in sync). Textures inside a `.glb` and per-region recoloring are not covered: a later package.
Tests: `cargo test -p engine-agent --lib recolor`.
