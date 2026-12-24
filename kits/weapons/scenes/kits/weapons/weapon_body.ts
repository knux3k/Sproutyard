// Kit `weapons`: the whole script for something that only holds a weapon (a turret, a test
// shooter). A player or an enemy with its own script imports weapon.ts instead.
import * as weapon from "./weapon";

export function start(self: Entity): void {
  weapon.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  weapon.onMessage(self, m);
}

export function update(self: Entity): void {
  weapon.update(self);
}

export function onDestroy(self: Entity): void {
  weapon.dispose(self);
}
