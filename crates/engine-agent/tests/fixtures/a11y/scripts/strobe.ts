// A full-screen panel that swaps black and white every 4 ticks: 7.5 flashes a second at 60 Hz.
export function update(self: Entity): void {
  const n = ((self.state.n as number) ?? 0) + 1;
  self.state.n = n;
  const v = Math.floor(n / 4) % 2;
  self.set("UiRect", { color: { r: v, g: v, b: v, a: 1 } });
}
