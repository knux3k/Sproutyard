// Works the ground stores of examples/ground-stores.scene.json (package WLD-16, decision
// 0580) for as long as the game runs: every half second a pump soaks lake water into the soil
// at the shore and a spring gives the same soil water back further along; every second a
// miner moves ore it digs into its spoil heap and, a second later, puts it back. Every move is
// exact, so the ore, soil and fluid ledgers stay balanced, which the suite checks.

export function start(self: Entity): void {
  self.state.soaked = 0;
  self.state.mined = 0;
}

export function update(self: Entity): void {
  const t = engine.tick;
  if (t % 30 === 0) {
    self.state.soaked += engine.groundStoreEdit({ mode: "soak", store: "soil", kind: "water", x: 10, z: 10, radius: 6, amount: 40 });
  }
  if (t % 30 === 15) {
    engine.groundStoreEdit({ mode: "spring", store: "soil", kind: "water", x: 24, z: 12, radius: 6, amount: 40 });
  }
  if (t % 120 === 0) {
    self.state.mined += engine.groundStoreEdit({ mode: "move", store: "ore", to: "spoil", x: 44, z: 44, radius: 8, amount: 25 });
  }
  if (t % 120 === 30 && engine.groundStore("ore", 44, 44) === 0) {
    engine.emit("ore_dug_out", { x: 44, z: 44 });
  }
  if (t % 120 === 60) {
    engine.groundStoreEdit({ mode: "move", store: "spoil", to: "ore", x: 44, z: 44, radius: 8, amount: 25 });
  }
}
