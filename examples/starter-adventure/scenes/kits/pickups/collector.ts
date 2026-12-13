// Kit `pickups`: the whole script for an entity that only collects (a test character, a
// cart). A player with its own script imports inventory.ts instead.
import * as inventory from "./inventory";

export function start(self: Entity): void {
  inventory.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  inventory.onMessage(self, m);
}

export function update(_self: Entity): void {}
