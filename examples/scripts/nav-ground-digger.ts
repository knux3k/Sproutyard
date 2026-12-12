// Digs a pit across the walkers' way in examples/nav-ground-pit.scene.json (package NAV-6,
// decision 0494): at tick 30 a row of strokes lowers a trench 3 m deep from z = -6 to 6 at
// x = 0, and the navigation area, which reads its ground through the ground seam, closes it
// over the next ticks; the walkers go round its ends. From tick 1200 the trench is filled and
// dug again every 10 s, for as long as the game runs (the stability mode's digging while
// agents walk). Lowering by the same strokes undoes raising exactly, so the ground stays
// bounded. Hooks and engine API: docs/ai/reference/sproutyard.d.ts.

function trench(mode: "raise" | "lower"): void {
  for (let z = -6; z <= 6; z += 2) {
    engine.groundEdit({ mode: mode, x: 0, z: z, radius: 2.5, amount: 300 });
  }
}

export function update(self: Entity): void {
  const t = engine.tick;
  if (t === 30) {
    trench("lower");
    engine.emit("dug", {});
  }
  if (t >= 1200 && t % 600 === 0) {
    // Filled at 1200, dug at 1800, filled at 2400, ...
    trench((t / 600) % 2 === 0 ? "raise" : "lower");
  }
}
