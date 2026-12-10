// Digs and builds the terrain of examples/fluid-terrain.scene.json while water flows over it
// (package PHY-10, decision 0482): at tick 60 a pit is dug in the plain beside a house and
// the spill from the lake runs into it; from tick 120, a bank in the lake rises and sinks
// again every two seconds and a pit under the fine tiles is dug and filled again, for as long
// as the game runs (the stability mode's sculpting while water flows). Lowering by the same
// stroke undoes raising exactly, so the ground stays bounded; the fluid's volume never
// changes, which the ledger checks.

export function start(self: Entity): void {
  self.state.dug = 0;
}

export function update(self: Entity): void {
  const t = engine.tick;
  if (t === 60) {
    engine.groundEdit({ mode: "lower", x: 22, z: 48, radius: 3, amount: 600 });
    self.state.dug = 1;
    engine.emit("dug", { x: 22, z: 48 });
  }
  if (t >= 120 && t % 120 === 0) {
    engine.groundEdit({ mode: "raise", x: 12, z: 10, radius: 4, amount: 800 });
    engine.groundEdit({ mode: "lower", x: 18, z: 30, radius: 2, amount: 400 });
  }
  if (t >= 120 && t % 120 === 60) {
    engine.groundEdit({ mode: "lower", x: 12, z: 10, radius: 4, amount: 800 });
    engine.groundEdit({ mode: "raise", x: 18, z: 30, radius: 2, amount: 400 });
  }
}
