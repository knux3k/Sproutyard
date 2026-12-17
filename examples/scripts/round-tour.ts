// Carries a stream anchor round a great circle of the round-world scale planet (package
// TLS-17), so tiles stream in ahead and out behind across face edges for as long as the run.
// The circle is tilted off every axis, so it crosses edges of four of the six faces.

const RADIUS = 1348.8; // the planet's 1,303.8 m plus the tiles' height range
const SPEED = 30; // metres a second
const DT = 1 / 60;

export function update(self: Entity): void {
  const a = (engine.tick * DT * SPEED) / RADIUS;
  const c = Math.cos(a);
  const s = Math.sin(a);
  // Start near the pole the crowd walks on, then along a circle through (0.48, 0, 0.88).
  self.set("Position", { x: RADIUS * s * 0.48, y: RADIUS * c, z: RADIUS * s * 0.877 });
}
