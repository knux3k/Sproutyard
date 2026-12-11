// Kit `workers`: the whole script for the entity that has the Crowd. A board with its own
// script imports workers.ts instead.
import * as workers from "./workers";

export function start(self: Entity): void {
  const w = workers.init(self);
  engine.everySliced(w.think_seconds, w.rows, think);
  engine.everySliced(w.match_seconds, 1, match);
}

export function onMessage(self: Entity, m: Message): void {
  workers.onMessage(self, m);
}

export function think(self: Entity, from: number, to: number): void {
  workers.think(self, from, to);
}

export function match(self: Entity): void {
  workers.match(self);
}

export function update(self: Entity): void {}
