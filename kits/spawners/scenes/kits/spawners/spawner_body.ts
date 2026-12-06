// Kit `spawners`: the whole script for an entity that only spawns. A game with more to do on
// the same entity imports spawner.ts instead.
import * as spawner from "./spawner";

export function start(self: Entity): void {
  spawner.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  spawner.onMessage(self, m);
}

export function update(self: Entity): void {
  spawner.update(self);
}
