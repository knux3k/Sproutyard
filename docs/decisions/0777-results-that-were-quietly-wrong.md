# 0777: Results that were quietly wrong

Status: accepted. Amends 0345 and 0365 (copies), 0503 (sounds), 0483 (bodies in
fluid), 0494 (crowds), and the start-up sweep of `docs/ai/MEMORY-AND-CRASHES.md`.

## Problem

Each of these gave no error; the game was just wrong.

- A crowd's flow fields started over at every change of the cells, so one moving obstacle kept
  them from ever finishing. With more than 16 goals the fields threw each other out. A crowd
  that could not reach its goal searched the whole area once per agent.
- Two terrain tiles read slightly different heights along their shared border.
- A double-sided surface lit from behind shadowed itself in spots.
- What an entity carried stayed in the old world cell when its carrier crossed a border.
- An `OnStart` sound started on the game's first tick only: never in the next scene, never for
  what was spawned.
- A voice whose source or listener crossed a world cell jumped away by a cell's side.
- Buoyancy reads what bodies pushed aside on the tick before (`Grid::disp`). That was not saved,
  so a restored run, a late joiner and a rollback parted from the run they came from.
- Prefabs and world cells refused components declared in `components.json`, or their scene did
  not load.
- The sweep at start-up deleted every folder in the runs root without a lock file, whoever made
  it. `SPROUTYARD_RUN_ROOT` on a folder with other things in it lost them.

## Decision

- Crowds: a build that is under way finishes on the cells it began with, then runs again;
  setting an obstacle to the cells it already covers is no change; more goals than fields take
  turns; agents bound for one unreachable goal share one search.
- Terrain normals and heights at a tile's border come from one rule on whole millimetres.
- Shadow lookups offset along the side of the surface that faces the viewer.
- What hangs under a member of a cell moves with it.
- `Newcomers`, a saved part of the audio module, holds the `OnStart` sources that have not
  started. A source gets on it when it is added or a scene brings it, off it when it starts.
- The player places source and listener by cell and offset.
- `disp` is written after the cells of a chunk's text, only where bodies push fluid aside. Old
  saves read as before.
- `copy::typed_components` gathers declared components into the entity's one store, and prefabs,
  clones and cells all use it. It asks the world for the declarations, since a script host's
  registry does not hold them.
- The sweep removes only a folder named as the engine names them whose lock it can take, or an
  empty one so named; it does not follow a root that is a link.

## Alternatives

- Leave `disp` out of the level around a body: nothing to save, but the fluid under a floating
  body stands lower by what the body displaces, so its neighbours would float too deep.
- Restart fields on each change but faster: any rate of change can outrun it.

## Consequences

- State hashes change for scenes with crowds beside moving obstacles, with sounds that now
  start, and with bodies floating in a field.
- A looping `OnStart` sound is not started again by a player that loads a save in a new
  process: the save says it has started. Unchanged from before.
- Proof: a test per item, each failing on the code before.
