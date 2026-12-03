// Kit `pickups`: something an item unlocks (a door, a gate, a chest lid). When an entity
// with tag `tag` holding `count` of `item` touches it, it records event `lock.opened`
// {item, by}, takes the items when `consume` is set (message `take` to the holder) and
// switches itself off (`setActive(false)`: no body, no drawing), so a solid door opens.
// Parameters in `self.state.lock`: `item` ("key"), `count` (1), `consume` (true),
// `tag` ("player").
import { count } from "./inventory";

function params(self: Entity): { item: string; count: number; consume: boolean; tag: string; open: boolean } {
  const p = self.state.lock ?? {};
  if (p.open === undefined) {
    self.state.lock = {
      item: p.item ?? "key",
      count: p.count ?? 1,
      consume: p.consume ?? true,
      tag: p.tag ?? "player",
      open: false,
    };
  }
  return self.state.lock;
}

function touch(self: Entity, other: Entity): void {
  const p = params(self);
  if (p.open || !other.has("Script") || (p.tag !== "" && !other.hasTag(p.tag))) return;
  if (count(other, p.item) < p.count) return;
  p.open = true;
  if (p.consume) engine.send(other, "take", { item: p.item, count: p.count });
  engine.emit("lock.opened", { item: p.item, by: other.id });
  self.setActive(false);
}

export function start(self: Entity): void {
  params(self);
}
export function onTriggerEnter(self: Entity, other: Entity): void {
  touch(self, other);
}
export function onCollisionEnter(self: Entity, other: Entity): void {
  touch(self, other);
}
export function update(_self: Entity): void {}
