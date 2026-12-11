// Kit `characters`: a thing to use in the kit's test scene. Tag an entity `usable`, give it
// this script, and the character's interact ray finds it; on the `interact` message it
// counts the uses in `self.state.uses` and lights up. A game puts its own script here.

export function onMessage(self: Entity, m: Message): void {
  if (m.kind !== "interact") return;
  self.state.uses = (self.state.uses ?? 0) + 1;
  self.patch("Material", { base_color: { r: 0.95, g: 0.8, b: 0.2 } });
  engine.emit("usable.used", { by: m.from, uses: self.state.uses });
}

export function update(_self: Entity): void {}
