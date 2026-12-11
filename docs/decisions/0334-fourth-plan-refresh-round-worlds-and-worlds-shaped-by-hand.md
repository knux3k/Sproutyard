# 0334: Fourth plan refresh: round worlds and worlds shaped by hand, eleven packages

Date: 2026-12-11. Status: accepted. Focuses 1 (modularity), 2 (limited context), 3
(performance), 4 (graphics).

## Context

The owner asked which packages the roadmap still lacks for two kinds of game built on the
engine: a world a player shapes by hand, and a large factory game played in a headset.
Read against the status board (148 of 228 packages done), most of what such games need is
on main or planned: the ten optional world modules of the third refresh (decision 0333),
the fluid packages, hands with any device. Eleven gaps were left, and the owner chose to
add all eleven on 2026-12-11. The largest is round terrain: the third refresh left it as
an open question with flat as the default, decision 0447 designed it, and the owner has
now asked for it. This is a scoped refresh, as the third was: it adds packages and their
seams and does not re-rank the queue.

## Decision

- **Eleven packages added**: WLD-15 (round worlds: terrain and cells on six faces), PHY-15
  (fluids, weather and crowds across the faces, more than one world in a scene), WLD-16
  (ground stores: named integer amounts in the ground), WLD-17 (scatter as state: copies
  that are taken, felled, planted and grown), WLD-18 (a whole world from one recipe file),
  INP-7 (hand gestures from any device), PHY-16 (structures built in stages that break
  into pieces split beforehand), KIT-20 (a workers kit), REN-15 (game shader gaps: cut-out
  shadows, data images, sorted blending, smaller image levels, a choice of tone curve),
  REN-16 (clouds and weather seen from above) and AST-16 (an asset bench: statistics,
  pictures, comparison and review verdicts for a model). All are Wave 2.
- **Round terrain is answered**: open question 1 of `docs/ai/roadmap/modules.md` now says
  round. Flat tiles stay the default and the cheaper path; a scene without the new
  component keeps its bytes and hashes. WLD-15 builds the design of decision 0447, and
  PHY-15 carries the grid modules over the face edges through one edge table in core, so
  no module learns the cube from another.
- **The same rules as the third refresh**: each new world module is optional and free when
  off, keeps integer state in the fixed step, stores and moves quantities without giving
  them meaning, meets other modules through hooks in core, and states its cost. The
  modules page gains a section with the gaps, the seams added and the order.
- **Pieces, not fracture**: PHY-16 breaks a structure into pieces that were split when the
  model was made. Cutting a mesh at run time, soft bodies and cloth stay not planned.
- **A second world page**: `roadmap/world.md` is at the size limit and holds one prefix,
  so WLD-15 to WLD-18 are on `roadmap/world-2.md` with the same area rules.
- **The input packages have a page of their own** (`roadmap/input.md`), moved unchanged:
  with INP-7 the shared page would have come within 2 KB of the limit while two user
  interface packages still had records to add.
- **The asset bench is AST-16**, in the assets page: it was proposed as a tools package,
  and the tools page is at the size limit. Its operations are named `asset_...`, so they
  land in the group AST-7 started.
- **Decision numbers**: the world, physics and rendering areas have no spare. The new
  packages hold spare numbers of other areas: 0605 to 0609 (XR) for WLD-15, PHY-15 and
  INP-7; 0596 to 0598 (PLT) for REN-15 and REN-16; 0579 to 0582 (NET) for WLD-16, WLD-17
  and WLD-18; 0626 to 0628 (SHP) for PHY-16 and AST-16; AST-16 also takes the assets
  spare, 0564. The spares of the language, accessibility and documentation areas were left
  alone: kits and templates in flight take theirs. KIT-20 takes a number when it is built,
  as kits do.
- **The queue** gains a table for these packages and their places in the lanes.

## Why

- Focus 1: each gap is closed by a mechanism any game can use, with the game's meaning
  left out: a store holds an amount and not ore, a gesture is a press and not what
  pressing does, a worker has needs the game names.
- Focus 2: a recipe file, a preview under 2 KB and operations for models let an agent make
  and judge a world or an asset without reading files or building scenes.
- Focus 3: every package states its cost. Round worlds cost flat scenes nothing; stores,
  scatter state and structures cost only where something changed.
- Focus 4: the game shader gaps and weather from above are the drawn side, each opt-in
  with reference images.

## Rejected

- Round terrain as a separate engine mode: two code paths for every module. A face is a
  flat grid, so each module keeps one path and asks a table at the edges.
- A mesh as the only round ground (today's way): nothing can be dug, streamed or saved in
  parts, and fluids cannot read it.
- Fracture at run time: it needs mesh cutting and collider building inside a tick, and the
  cost cannot be bounded for a headset.
- Ground amounts as extra fluid types: fluids flow and settle every step; amounts in the
  ground mostly stay, and would pay the fluid step for nothing.
- An entity per plant: a forest of 100,000 would be 100,000 transforms. Rows with one
  taken out while a hand holds it is the pattern crowds proved.
- Gestures recognised by each game from raw poses: every game would write them once per
  device, outside the recording's guarantees.
- Raising the page size limit for the world and tools pages: the limit is what keeps one
  package cheap to read.

## Not done yet

- The cost targets are aims, not measurements. Each package measures.
- The "Start next" table and the ranking of the queue were left as they stand; the next
  full refresh rewrites the queue.
- Caves and overhangs (open question 3) and voice chat stay not planned.
- Far stand-ins for round worlds are left to WLD-13 as a pending part once WLD-15 is on
  main.
