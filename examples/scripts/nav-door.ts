// Closes this entity's door link at tick 30 and opens it again at tick 900 (package NAV-2,
// decision 0487): agents whose route went through the doorway plan again each time.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

export function update(self: Entity): void {
  const link = self.get("NavLink");
  if (!link) return;
  const open = engine.tick < 30 || engine.tick >= 900;
  if (link.open !== open) {
    link.open = open;
    self.set("NavLink", link);
    engine.emit(open ? "door_opened" : "door_closed", {});
  }
}
