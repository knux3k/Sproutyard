// Walks back and forth over eight cells of 20 m placed 5,000 km from the origin (package
// WLD-12): its `CellPosition` changes as it goes, and the distance to the first ground slab
// is read through `engine.cells.relative`, which the test compares with the cells.

export function update(self: Entity): void {
  const c = self.get("CellPosition")!;
  const input = self.get("CharacterInput")!;
  if (c.x >= 250005 && input.move_x > 0) self.set("CharacterInput", { ...input, move_x: -1 });
  if (c.x <= 250000 && input.move_x < 0) self.set("CharacterInput", { ...input, move_x: 1 });
  const d = engine.cells.relative(self, engine.find("ground_1")!);
  engine.game.set("to_first", d ? Math.round(d.x * 1000) / 1000 : null);
}
