// Kit `scoreboard`: the whole script for the rules entity of a game that only counts (a test
// scene). A game with its own rules imports scoreboard.ts instead.
import * as board from "./scoreboard";

export function start(self: Entity): void {
  board.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  board.onMessage(self, m);
}

export function update(self: Entity): void {
  board.update(self);
}
