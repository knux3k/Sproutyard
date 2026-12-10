// Kit `grid`: the whole script for a board that plays Breakthrough (`breakthrough.ts`).
// Put it on one entity (`board`); set the size with ScriptInit `{"data":"{\"grid\":{\"w\":6,\"h\":6}}"}`.
// For other rules, import `grid.ts` into your own script (see its header).

import * as grid from "./grid";
import { breakthrough } from "./breakthrough";

export function start(self: Entity): void {
  grid.init(self, breakthrough);
}

export function update(self: Entity): void {
  grid.step(self, breakthrough);
}

export function onMessage(self: Entity, m: Message): void {
  grid.onMessage(self, m, breakthrough);
}
