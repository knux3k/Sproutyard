export function bump(self: Entity, by: number): number {
  self.state.n = (self.state.n ?? 0) + by;
  return self.state.n;
}
