// Walks back and forth across a 240 m world of 40 m cells (package WLD-11), so cells load
// ahead of it and leave behind it. Writes what `engine.cells` says about where it stands
// into the game state, which the tests read.

export function update(self: Entity): void {
  const p = self.get("Position")!;
  const v = self.get("Velocity")!;
  if (p.x > 220 && v.x > 0) self.set("Velocity", { x: -15, y: 0, z: 0 });
  if (p.x < 20 && v.x < 0) self.set("Velocity", { x: 15, y: 0, z: 0 });
  const cell = engine.cells.at(p);
  engine.game.set("cell", cell);
  engine.game.set("state", cell ? engine.cells.state(cell.x, cell.z) : "none");
  engine.game.set("band", engine.cells.band({ x: p.x + 60, y: 0, z: p.z }));
}
