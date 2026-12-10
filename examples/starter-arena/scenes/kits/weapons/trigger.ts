// Kit `weapons`: presses triggers in the kit's own tests. ScriptInit `trigger` is a list of
// {tick, to, kind} that sends the message `kind` ("fire", "reload", "ammo" with `amount`) to
// the entity named `to` on that tick; `repeat` {tag, every} sends `fire` to every entity with
// the tag each `every` ticks.
export function update(self: Entity): void {
  for (const t of self.state.trigger ?? []) {
    if (t.tick !== engine.tick) continue;
    const to = engine.find(t.to);
    if (to) engine.send(to, t.kind, t.kind === "ammo" ? { amount: t.amount ?? 1 } : {});
  }
  const r = self.state.repeat;
  if (r && engine.tick % r.every === 0) {
    for (const e of engine.tagged(r.tag)) engine.send(e, "fire", {});
  }
}
