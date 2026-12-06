// Reads one action: the unbound-action fixture's map binds only `jump`.
export function update(self: Entity): void {
  if (engine.pressed("fire")) engine.log("fire");
}
