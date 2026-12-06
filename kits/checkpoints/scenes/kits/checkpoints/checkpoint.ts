// Kit `checkpoints`: a checkpoint. When an entity with tag `tag` touches it (sensor or
// solid), it sends that entity `checkpoint` {id, x, y, z} with its own position. The
// entity's respawn.ts remembers it. Parameter in `self.state.checkpoint`: `tag` ("player").

function tagOf(self: Entity): string {
  const p = self.state.checkpoint ?? {};
  if (p.tag === undefined) self.state.checkpoint = { tag: "player" };
  return self.state.checkpoint.tag;
}

function touch(self: Entity, other: Entity): void {
  const tag = tagOf(self);
  if (!other.has("Script") || (tag !== "" && !other.hasTag(tag))) return;
  const t = self.get("Transform");
  if (!t) return;
  const p = t.translation;
  engine.send(other, "checkpoint", { id: self.id, x: p.x, y: p.y, z: p.z });
}

export function start(self: Entity): void {
  tagOf(self);
}
export function onTriggerEnter(self: Entity, other: Entity): void {
  touch(self, other);
}
export function onCollisionEnter(self: Entity, other: Entity): void {
  touch(self, other);
}
export function update(_self: Entity): void {}
