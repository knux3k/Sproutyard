// Kit `pickups`: a thing to collect. When an entity with tag `tag` touches it (sensor or
// solid), it sends that entity `pickup` {item, count}, records event `pickup.taken`
// {item, count, by} and removes itself. Parameters in `self.state.pickup`: `item`
// (default "coin"), `count` (1), `tag` ("player").

function params(self: Entity): { item: string; count: number; tag: string; taken: boolean } {
  const p = self.state.pickup ?? {};
  if (p.taken === undefined) {
    self.state.pickup = {
      item: p.item ?? "coin",
      count: p.count ?? 1,
      tag: p.tag ?? "player",
      taken: false,
    };
  }
  return self.state.pickup;
}

function touch(self: Entity, other: Entity): void {
  const p = params(self);
  if (p.taken || !other.has("Script") || (p.tag !== "" && !other.hasTag(p.tag))) return;
  p.taken = true;
  engine.send(other, "pickup", { item: p.item, count: p.count });
  engine.emit("pickup.taken", { item: p.item, count: p.count, by: other.id });
  self.destroy();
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
