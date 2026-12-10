// Kit `health`: the whole script for something that only has health (a crate, a target, a
// test character). Parameters in `self.state.health` (see health.ts) plus
// `self.state.on_death`: "destroy" (default), "disable" or "keep".
import * as health from "./health";

export function start(self: Entity): void {
  health.init(self);
}

export function onMessage(self: Entity, m: Message): void {
  if (health.onMessage(self, m) || m.kind !== "died") return;
  const what = self.state.on_death ?? "destroy";
  if (what === "destroy") self.destroy();
  else if (what === "disable") self.setActive(false);
}

export function update(_self: Entity): void {}
