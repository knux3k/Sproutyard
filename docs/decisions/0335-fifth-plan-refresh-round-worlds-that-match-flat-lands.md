# 0335: Fifth plan refresh: round worlds that match flat lands, nine packages

Date: 2026-12-17. Status: accepted. Focuses 1 (modularity), 3 (performance), 4 (graphics).

## Context

A game on the engine measured one round world at scale on main `6bd5365`: streamed terrain
tens of metres above the sphere, a sea, world weather, 2,000 crowd rows and two hands. The
tick held (1.5 to 1.9 ms). Five features that work on flat land did not work on the round
world, three smaller ones had workarounds, and the game's contracts found that engine-sdk
does not offer the scene folder or the file layer. The owner asked for packages in the usual
form, in the game's order of need, with the scale scene as the proof where it fits.

What the roadmap already covered: WLD-15 named "`NavSurface` from tiles" unchecked and
NAV-6 named round ground unchecked; PHY-15 named round fluid drawing, fine tiles and wind
unchecked; WLD-13's round part (decision 0756) drew stand-ins but tests the horizon from
the anchor; ANI-10 named cameras high above a crowd unchecked; DOC-3 offered 32 names and
said which modules come next. No package built any of them.

## Decision

- **Nine packages** on a new page, `docs/ai/roadmap/round-worlds.md`, each keeping its
  area's prefix: NAV-7 (crowds and paths on round ground), PHY-18 (fine water on round
  worlds), WLD-19 (the ground seam answers unloaded tiles coarse, from file or noise),
  WLD-20 (water drawn on round worlds), REN-20 (clouds from a round world's weather),
  WLD-21 (far stand-ins from the drawing camera; a bake keeps cameras and placed entities),
  ANI-11 (crowd image cards on a round world), TLS-17 (one-time heap growth with streamed
  tiles) and DOC-8 (the scene folder and the file layer in engine-sdk). All Wave 2.
- **One proof scene**: NAV-7 lands a new example, round-world-scale, the engine's own scene of
  the same shape as the game's spike (no content, names or numbers of the game), with a
  stability mode and its tick time. The others prove themselves on variants of it.
- **Ground stays behind the seam**: navigation and fluids read a round world's ground one
  face at a time through the ground seam, never the terrain's tiles. The face side of the
  strip comes from the terrain module through a hook in core, because only it knows its
  tiles.
- **Decision numbers**: the last spares of the core (0359), platforms (0599) and tools
  (0652 to 0654) areas go to the five design packages. WLD-21, ANI-11, TLS-17 and DOC-8 are
  fixes or small additions: a real choice there takes the next number from 0705.
- **The queue** gains a table in the game's order of need, with DOC-8 alongside because it
  is small and unblocks the game's data loading.

## Why

- Focus 1: each gap is closed where a flat feature already lives, by the same component
  where one exists (`NavGround` beside a `NavSurface`), so a game learns nothing new.
- Focus 3: every package states its cost against the flat path on one shared scene.
- Focus 4: water and clouds are the drawn side of what the simulation already does.

## Rejected

- One package for all five round gaps: too large for a session, and the five touch five
  crates that can run side by side.
- Ray probes against coarse colliders for far ground: bodies for ground nobody stands on,
  and still nothing for the fluid field.
- Putting these packages on their areas' pages: the physics and world pages are at their
  size limit, and one page keeps the shared scene and rules in one place.
