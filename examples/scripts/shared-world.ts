// Keeps every part of examples/shared-world.scene.json busy for as long as it runs (package
// NET-24): a scout walks a circle, so the world's anchor moves and terrain tiles load and
// unload at the edges; two lakes are poured at the start and a bank in one rises and sinks
// while a pit beside it opens and closes, so water and paths follow changed ground; 2,000
// walkers are sent on to the next corner every forty seconds; trees are felled to stumps,
// which grow back.

const C = 192; // the middle of the world, metres
const LAP = 7200; // ticks a lap of the scout: two minutes
const TREES = 6;
const CROWD = 1000;
const CORNERS = [[-80, -80], [80, -80], [80, 80], [-80, 80]];

export function start(self: Entity): void {
  self.state.sent = 0;
}

export function update(self: Entity): void {
  const t = engine.tick;
  const a = ((t % LAP) / LAP) * 2 * Math.PI;
  const x = C + 60 * Math.cos(a);
  const z = C + 60 * Math.sin(a);
  const h = engine.groundHeight(x, z);
  self.set("Position", { x, y: h === h ? h : 0, z });
  if (t === 60) {
    // The ground is loaded: water and walkers find their places on it.
    engine.fluidAdd("water", C, C, 30, 2500);
    engine.fluidAdd("water", C - 50, C + 40, 20, 1200);
    for (let k = 0; k < 4; k++) {
      const points: Vec3[] = [];
      for (let i = 0; i < 500; i++) {
        points.push({ x: C + CORNERS[k][0] - 19 + (i % 25) * 1.5, y: 4, z: C + CORNERS[k][1] - 15 + Math.floor(i / 25) * 1.5 });
      }
      engine.crowdAddMany(CROWD, points, (k + 1) % 4, k % 2, k);
    }
  }
  // Lowering by the same stroke undoes raising exactly, so the ground stays bounded.
  if (t > 60 && t % 240 === 0) {
    const up = (t / 240) % 2 === 1;
    engine.groundEdit({ mode: up ? "raise" : "lower", x: C, z: C, radius: 8, amount: 1200 });
    engine.groundEdit({ mode: up ? "lower" : "raise", x: C + 22, z: C - 8, radius: 5, amount: 800 });
  }
  if (t > 60 && t % 2400 === 0) {
    self.state.sent += 1;
    for (let tag = 0; tag < 4; tag++) engine.crowdGoal(CROWD, (tag + 1 + self.state.sent) % 4, { tag });
  }
  if (t > 60 && t % 300 === 150) {
    engine.scatterSetStage(TREES, 1, { item: 0, stage: 0, near: [x, z, 12] }, 3);
  }
}
