// Kit `mechanisms`: the test scene's check. The character standing on the lift (`rider`) must
// keep its place on it while the lift moves: from tick 30 on, a `slipped` event says it moved
// more than 1 cm against the lift.
export function update(self: Entity): void {
  const lift = engine.find("lift");
  const rider = engine.find("rider");
  if (!lift || !rider || engine.tick < 30) return;
  const a = lift.get("Transform")?.translation;
  const b = rider.get("Transform")?.translation;
  if (!a || !b) return;
  // The lift has already moved this tick, the rider has not: compare with where the lift was.
  const l = self.state.lift ?? a;
  self.state.lift = { x: a.x, y: a.y, z: a.z };
  const rel = [b.x - l.x, b.y - l.y, b.z - l.z];
  if (engine.tick === 30) self.state.rel = rel;
  const was = self.state.rel;
  if (!was) return;
  const d = Math.hypot(rel[0] - was[0], rel[1] - was[1], rel[2] - was[2]);
  if (d > 0.01) engine.emit("slipped", { by: d });
}
