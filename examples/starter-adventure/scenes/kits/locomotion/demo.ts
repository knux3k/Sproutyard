// Kit `locomotion`: stands in for a player in the kit's own test. It sets the character's
// input at fixed ticks (walk, run, jump, stop) and lets the kit drive the animation.
import { drive } from "./locomotion";

export function update(self: Entity): void {
  const t = engine.tick;
  const forward = t < 30 ? 0 : t < 90 ? 0.4 : t < 200 ? 1 : 0;
  self.set("CharacterInput", { move_x: 0, move_forward: forward, jump: t === 120 });
  drive(self);
}
