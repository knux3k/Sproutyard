// Kit `menus`: stands in for the game in the kit's own tests. It moves one step along x
// every game tick, so a test can see that a pause stopped it and a resume started it.
export function update(self: Entity): void {
  const t = self.get("Transform");
  if (t) self.patch("Transform", { translation: { x: t.translation.x + 1 } });
}
