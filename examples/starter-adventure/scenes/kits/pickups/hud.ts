// Kit `pickups`: a screen counter (`UiNode` + `UiText`) showing how many of `item` the
// first entity tagged `tag` holds, as "<label> <count>". It writes the text only when the
// count changes. Parameters in `self.state.hud`: `item` ("coin"), `tag` ("player"),
// `label` ("Coins").
import { count } from "./inventory";

export function start(self: Entity): void {
  const p = self.state.hud ?? {};
  self.state.hud = {
    item: p.item ?? "coin",
    tag: p.tag ?? "player",
    label: p.label ?? "Coins",
    shown: -1,
  };
}

export function update(self: Entity): void {
  const h = self.state.hud;
  const holder = engine.tagged(h.tag)[0];
  const n = holder ? count(holder, h.item) : 0;
  if (n === h.shown) return;
  h.shown = n;
  self.patch("UiText", { text: `${h.label} ${n}` });
}
