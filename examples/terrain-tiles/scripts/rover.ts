// Drives a rover back and forth across a 512 m world of 64 m terrain tiles (package WLD-9).
// The rover is the world cells' anchor, so tiles load ahead of it and unload behind it. Every
// half second it digs a hole beside its track and a second later fills the same hole by the
// same stroke: lowering undoes raising exactly, so the ground stays bounded however long the
// game runs, and the edits of every tile it passed stay in the scene state.

export function start(self: Entity): void {
  self.state.digs = 0;
}

export function update(self: Entity): void {
  const p = self.get("Position")!;
  const v = self.get("Velocity")!;
  if (p.x > 440 && v.x > 0) self.set("Velocity", { x: -20, y: 0, z: 0 });
  if (p.x < 70 && v.x < 0) self.set("Velocity", { x: 20, y: 0, z: 0 });
  const h = engine.groundHeight(p.x, p.z);
  if (h === h) self.set("Position", { x: p.x, y: h, z: p.z });
  const t = engine.tick;
  if (t > 0 && t % 30 === 0) {
    // A hole on a 16 m grid beside the track, so passes back and forth dig the same holes.
    const x = Math.round(p.x / 16) * 16;
    const z = p.z - 14;
    engine.groundEdit({ mode: "lower", x, z, radius: 5, amount: 300 });
    engine.groundEdit({ mode: "paint", x, z, radius: 4, amount: 200, layer: 1 });
    self.state.digs += 1;
    self.state.lastX = x;
    self.state.lastZ = z;
    engine.emit("dug", { x, z: Math.round(z) });
  }
  if (t > 0 && t % 30 === 20 && self.state.digs > 0) {
    engine.groundEdit({ mode: "raise", x: self.state.lastX, z: self.state.lastZ, radius: 5, amount: 300 });
  }
}
