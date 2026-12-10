// Counts the clip events (decision 0454) of its puppet by mark name in the entity's state,
// with the tick of the last one. Used by examples/puppet-stride.scene.json.
export function onAnimEvent(self: Entity, event: AnimEvent): void {
  const s = self.state;
  s[event.name] = (s[event.name] ?? 0) + 1;
  s.last = engine.tick;
  self.state = s;
}

export function update(_self: Entity): void {}
