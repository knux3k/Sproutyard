// Kit `enemies`: the whole script for an enemy. An enemy with its own script imports
// enemy.ts instead.
import * as enemy from "./enemy";

export function start(self: Entity): void {
  enemy.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  enemy.onMessage(self, m);
}

export function update(self: Entity): void {
  enemy.update(self);
}
