// Kit `checkpoints`: the whole script for an entity that only respawns (a test character).
// A player with its own script imports respawn.ts instead.
import * as respawn from "./respawn";

export function start(self: Entity): void {
  respawn.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  respawn.onMessage(self, m);
}

export function update(self: Entity): void {
  respawn.update(self);
}
