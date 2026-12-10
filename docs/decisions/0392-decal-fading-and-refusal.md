# 0392: Decals are presentation: fading by game time, refusal by a marker

Date: 2026-12-10. Status: accepted. Focuses 2 (context), 3 (performance), 1 (modularity).
Roadmap package REN-7.

## Context

Decision 0391 draws decals. Two parts of the package touch the simulation's edge: marks
that fade (`fade_seconds`), and entities that decals must not land on (a character standing
in its own blob shadow's box, glass, a screen). The roadmap's rule is to decide first:
simulation or presentation.

## Options

1. A system ages each decal (a hidden age component it writes every tick) and despawns the
   entity when it has faded. Saved and hashed; a decal entity disappears by itself.
2. The decal stores the game tick it started (`start_tick`, as `SpriteAnim` does, decision
   0442), and the renderer works out what is left of the fade from game time. No system,
   nothing written per tick; the game despawns the entity when it wants.
3. The renderer remembers when it first saw each decal. Depends on when frames are drawn,
   so a headless screenshot and a window disagree.

For refusal: a flag on `Model` or `Material` (changes existing components, which the rules
forbid), or a marker component that turns a bit on the entity's instances.

## Decision

- Option 2. `Decal`, `DecalSurface` and `RefuseDecals` are presentation: the renderer reads
  them and no system does; a scene without them hashes and draws as before. The fade is
  `1 - t²` over `fade_seconds` from `start_tick` (game ticks, so a paused game holds it), so
  a mark keeps most of its strength for a while and then goes. A faded decal is left out of
  the frame (it costs nothing); its entity stays until the game removes it, with the
  existing `DestroyAt { tick }` (or `engine.destroy`), which is where the game already
  decides about its own entities.
- `RefuseDecals` is a marker component. The renderer sets bit 64 of the instance's
  `params.w` (bits 8 to 32 are the debug view's level of detail) on every model and skinned
  model of a refusing entity while the frame has decals; the lit shader skips the decal walk
  for that draw. Bulk copies (`BulkDraw`) and crowds have no entity and cannot refuse.

## Consequences

- No new per-tick work, nothing saved or hashed, replays and headless pictures agree.
- A game that spawns many marks gives them `DestroyAt` too; the skill page says so.
- Focuses: context (plain fields, one marker), performance (nothing per tick; refused draws
  skip the walk), modularity (games keep control of their entities).
