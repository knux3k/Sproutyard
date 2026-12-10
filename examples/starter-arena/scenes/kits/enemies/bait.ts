// Kit `enemies`: stands in for the player in the kit's own test. Parameters (ScriptInit
// `bait`): `moves` is a list of {tick, x, z} jumps to a place at a tick; `hits` is a list of
// {tick, to} that send `damage` to the entity named `to`. It counts `damage` it takes.
export function start(self: Entity): void {
  self.state.hits = self.state.hits ?? 0;
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "damage") self.state.hits = (self.state.hits ?? 0) + 1;
}

export function update(self: Entity): void {
  const b = self.state.bait ?? {};
  for (const mv of b.moves ?? []) {
    if (mv.tick === engine.tick) self.patch("Transform", { translation: { x: mv.x, z: mv.z } });
  }
  for (const h of b.hits ?? []) {
    const to = engine.find(h.to);
    if (h.tick === engine.tick && to) engine.send(to, "damage", { amount: 1 });
  }
}
