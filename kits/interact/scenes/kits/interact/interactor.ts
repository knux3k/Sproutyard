// Kit `interact`: the whole script for an entity that only interacts (moved by physics, a
// character controller or another kit). A player with its own script imports interact.ts.
import * as interact from "./interact";

export function start(self: Entity): void {
  interact.init(self);
}

export function update(self: Entity): void {
  interact.update(self);
}
