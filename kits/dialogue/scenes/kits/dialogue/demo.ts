// Kit `dialogue`: the box script of the test scene, and the one to copy. It imports the
// game's dialogue files, names them in FILES and hands the engine's calls to the kit. The demo
// part: five coins to start with, and the guard is spoken to again half a second after each
// conversation ends, so one recording can walk several branches.
import * as dialogue from "./dialogue";
import guard from "./guard.dialogue";

const FILES = { guard };

export function start(self: Entity): void {
  if (engine.game.get("coins") === undefined) engine.game.set("coins", 5);
  self.state.idle = 0;
  dialogue.init(self, FILES);
}

export function update(self: Entity): void {
  dialogue.update(self, FILES);
  if (dialogue.active(self)) self.state.idle = 0;
  else if (++self.state.idle === 30) dialogue.open(self, FILES, "guard");
}

export function onMessage(self: Entity, m: Message): void {
  dialogue.onMessage(self, FILES, m);
}
