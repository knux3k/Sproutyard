// Kit `weapons`: a target for the kit's own tests. It counts the `damage` it takes in
// `self.state.hits` and emits `dummy.hit {amount}` on the tick each arrives.
export function start(self: Entity): void {
  self.state.hits = self.state.hits ?? 0;
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind !== "damage") return;
  self.state.hits = (self.state.hits ?? 0) + 1;
  engine.emit("dummy.hit", { amount: m.detail?.amount ?? 1 });
}

export function update(_self: Entity): void {}
