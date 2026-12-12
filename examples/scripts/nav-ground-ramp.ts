// Raises a ramp for the walkers of examples/nav-ground-ramp.scene.json (package NAV-6,
// decision 0494): their goal is on a mesa 2 m high whose sides are too steep, so until tick
// 120 they wait at its foot with the status Partial. Then eight flatten strokes lay a ramp
// west of it, 0.25 m higher every half metre (a grade of 0.5, steps under the area's 0.3 m),
// a ninth joins the ramp's top to the mesa's rim, the navigation area reads the new ground and
// the walkers climb it.
// Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

export function update(self: Entity): void {
  if (engine.tick !== 120) return;
  for (let k = 0; k < 8; k++) {
    engine.groundEdit({ mode: "flatten", x: -0.5 + 0.5 * k, z: 0, radius: 2, amount: 65535, height: 525 + 25 * k });
  }
  engine.groundEdit({ mode: "flatten", x: 5, z: 0, radius: 1.5, amount: 65535, height: 700 });
  engine.emit("ramp_raised", {});
}
