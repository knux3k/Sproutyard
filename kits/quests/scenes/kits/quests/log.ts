// Kit `quests`: the whole script for the quest log entity (tag it `quests`). A game with its
// own script imports quests.ts instead.
import * as quests from "./quests";

export function start(self: Entity): void {
  quests.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  quests.onMessage(self, m);
}

export function update(_self: Entity): void {}
