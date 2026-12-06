// Adds a scene of 1,000 fixed colliders and removes it again every six ticks (decision 0349),
// so a long run shows whether entities, bodies or memory grow.

export function update(self: Entity): void {
  const phase = engine.tick % 6;
  if (phase === 0) engine.addScene("crowd.scene.json", "crowd");
  if (phase === 3) engine.removeScene("crowd");
}
