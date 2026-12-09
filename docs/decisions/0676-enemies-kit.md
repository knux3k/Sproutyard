# 0676: Enemies kit

Date: 2026-12-09. Status: accepted (KIT-10). Focuses 1 (modularity), 2 (limited context),
3 (performance).

## Decision

- The kit `enemies` has `enemy.ts` (a module the enemy's script imports), `enemy_body.ts`
  (the whole script) and `bait.ts` (a stand-in player for the kit's tests).
- One state machine in `self.state.enemy`: `patrol`, then `chase` or `shoot` on sight, `return`
  after `lose_seconds` without sight, `flee` below `flee_below` of full hit points, `dead`.
  Every change emits `enemy.state {from, to}`.
- It walks only by setting the `NavAgent` goal (a goal under 0.25 m from the last one is left
  alone, so no route is planned again). It never moves a body itself.
- Sight is a view cone (`fov`, around the way it walks) and one `engine.raycast` from `eye`
  to the target, run every `think_every` ticks shifted by the entity id. The whole turn is
  skipped between those ticks. Within 0.9 of the touch range the target counts as seen
  without a ray: a ray that starts inside a collider hits nothing.
- Damage goes out as the message `damage {amount}`: touch while chasing, a hit-scan shot
  while shooting (the look's ray is the clear line). The enemy takes `damage` and `heal`
  for its own `hp`; `hp: 0` leaves hit points to the health kit, whose `state.health` the
  flee check then reads. The kits do not import each other.

## Why

- A navigation agent and a ray are all sight and walking need, so the kit works alone.
- Looking every fifth tick is the cost control: 200 enemies and 4 players run at about 8 ms
  a tick mean in a release build (4-core cloud CPU, 400 ticks); each look is about 60 us.
  Most of the rest is the engine's per-turn script state handling, not the kit's logic.

## Rejected

- Importing the health kit's files for hit points: kits talk through messages.
- A look every tick: five times the sight cost for no change a player can see.
- Weapons in the enemy (projectiles, ammunition): that is KIT-11. The shot here is an instant
  hit with the message a bullet would also send.

## Consequences

- A navigation area blocks the cells of colliders, so an enemy stops about a body width from
  a player: the default touch range is 1.5 m.
- Behaviours run in 5-tick steps; waits and timers are rounded to them.
- Cost: see `kit.json`.
