// Takes the free pickup with the lowest id every ten ticks, heals by its value and tells
// listeners (decisions 0366, 0367). Once all are taken it drops them all and is hurt, so a
// long run goes round. Reads and writes declared components only.
export function update(self: Entity): void {
  if (engine.tick % 10 !== 5) return;
  const pickups = engine.query("Pickup");
  const free = pickups.filter((p) => p.get("Pickup")?.owner === null);
  const h = self.get("Health")!;
  if (free.length === 0) {
    for (const p of pickups) p.patch("Pickup", { owner: null });
    self.patch("Health", { hp: Math.max(1, h.hp - 5) });
    return;
  }
  const p = free[0];
  const pickup = p.get("Pickup")!;
  p.patch("Pickup", { owner: self.id });
  self.patch("Health", { hp: Math.min(h.max, h.hp + Math.round(pickup.value)) });
  engine.emit("pickup_taken", { pickup: p.id, value: pickup.value });
}
