// Fires a ray, a sweep and an overlap query across a tile map on tick 3 and keeps what they
// name in self.state (decision 0446). Used by examples/tile-ray.scene.json.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.
export function update(self: Entity): void {
  if (engine.tick !== 3) return;
  const at = self.get("Transform")?.translation;
  if (!at) return;
  const east = { x: 1, y: 0, z: 0 };
  const ray = engine.raycast(at, east, 50, self);
  const sweep = engine.shapeCast({ Ball: { radius: 0.2 } }, at, east, 50);
  const along = engine.raycastAll(at, east, 50);
  const wall = engine.overlap({ Cuboid: { half_extents: [0.4, 0.4, 0.5] } }, { x: 8.5, y: -3.5, z: 0 });
  self.state.ray = ray ? { map: ray.entity.id, tile: ray.tile, distance: ray.distance } : null;
  self.state.sweep = sweep ? { map: sweep.entity.id, tile: sweep.tile } : null;
  self.state.along = along.length;
  self.state.overlap = wall.map((e) => e.id);
  engine.emit("tile_ray", { hit: ray ? ray.tile : null });
}
