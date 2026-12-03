# 0381: Which point and spot lights get shadow maps

Date: 2026-12-03. Status: accepted. Focuses 3 (performance) and 4 (graphics). Roadmap
package REN-1.

## Context

Point and spot lights with `CastShadows` share `MAX_LOCAL_SHADOW_LAYERS` (24) shadow maps: a
spot light takes one, a point light six. Lights got maps in entity id order until the maps
ran out, and only among the first 16 lights. With many lights (decision 0380) a scene can ask
for far more maps than exist, and an id order hands them to lamps across the map while the
one next to the player has none. Changing the set from one frame to the next made shadows
appear and vanish at once.

## Options

1. Keep id order. Stable, but blind to where the camera is.
2. Rank by distance only. Ignores a dim lamp near the eye beating a bright one a little
   farther.
3. Rank by brightness over squared distance from the eye (the same measure that orders the
   light lists), and fade each picked light's shadow by how far its rank is above the cut.
   A fade over time would need renderer state that depends on frame history, so the same
   frame could draw differently; a fade by rank keeps every frame a pure function of its data.

## Decision

Option 3 (`shadows::choose_casters`).

- When every light that asks fits in the 24 maps, all of them get maps, laid out in id order
  exactly as before: no existing scene changes.
- Otherwise lights are taken in priority order (`light_lists::score`, ties in id order) while
  they fit. A point light that does not fit is skipped and a spot light behind it may still
  take a single map.
- Shadow strength: with `cut` the score of the best light left out, a picked light's strength
  is `smoothstep(0, 1, (score / cut - 1) / 0.5)`. A light about to lose its map (its score
  near `cut`) casts almost no shadow, and the light that takes its place starts at almost
  none, so swapping them changes the picture by little. The strength reaches 1 at one and a
  half times `cut`. The shader blends `1 - strength * (1 - shadow)` only when the strength is
  below 1, so full-strength shadows are computed exactly as before.
- Only lights that got maps are passed to culling as shadow lamps (was: every light asking).

## Consequences

- The proof scene `examples/many-lights.scene.json` asks for 30 maps from five point lights;
  the four with the highest scores get them.
- A swap is not perfectly invisible: the light left out drops from a faint shadow to none.
  The strength curve keeps that step small.
