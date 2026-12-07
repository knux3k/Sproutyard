// Sculpts the terrain of examples/terrain-valley.scene.json while the game runs (decision
// 0428): every half second a mound rises at the next point of a ring and is painted with the
// rock layer; at tick 120 a pad is flattened. Every stroke is integer, so two runs give the
// same ground bytes and the same state hash. After the ring, a mound beside the pad rises and
// sinks again every second for as long as the game runs (the stability mode's runtime
// sculpting); lowering by the same stroke undoes raising exactly, so the ground stays bounded.

export function start(self: Entity): void {
  self.state.strokes = 0;
  self.state.padHeight = -1;
}

export function update(self: Entity): void {
  const t = engine.tick;
  if (t > 0 && t % 30 === 0 && self.state.strokes < 12) {
    const a = (self.state.strokes * Math.PI) / 6;
    const x = Math.cos(a) * 40;
    const z = Math.sin(a) * 40;
    engine.groundEdit({ mode: "raise", x, z, radius: 9, amount: 600 });
    engine.groundEdit({ mode: "paint", x, z, radius: 7, amount: 220, layer: 1 });
    self.state.strokes += 1;
    engine.emit("sculpted", { x: Math.round(x), z: Math.round(z) });
  }
  if (self.state.strokes >= 12 && t % 60 === 15) {
    engine.groundEdit({ mode: "raise", x: 20, z: -8, radius: 6, amount: 300 });
  }
  if (self.state.strokes >= 12 && t % 60 === 45) {
    engine.groundEdit({ mode: "lower", x: 20, z: -8, radius: 6, amount: 300 });
  }
  if (t === 120) {
    // A flat pad at the height of its centre (steps of 5 mm).
    const h = engine.groundHeight(0, 0);
    const steps = Math.round(h / 0.005);
    engine.groundEdit({ mode: "flatten", x: 0, z: 0, radius: 14, amount: 4000, height: steps });
    engine.groundEdit({ mode: "paint", x: 0, z: 0, radius: 12, amount: 255, layer: 2 });
    self.state.padHeight = steps;
    engine.emit("pad", { steps });
  }
}
