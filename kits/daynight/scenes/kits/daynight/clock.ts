// Kit `daynight`: the whole script for the clock entity (tag it `daynight`). A game with its
// own script for that entity imports ./daynight instead.
import * as dn from "./daynight";

export function start(self: Entity): void {
  dn.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  dn.onMessage(self, m);
}

export function update(self: Entity): void {
  dn.update(self);
}
