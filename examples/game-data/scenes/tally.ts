// Listens for taken pickups and counts them; each event it hears is recorded once more as
// `heard`, so a test sees the order listeners heard it in.
export function start(self: Entity): void {
  engine.listen("pickup_taken");
  self.state.count = 0;
}
export function onEvent(self: Entity, event: EngineEvent): void {
  self.state.count += 1;
  self.state.last = event.tick;
  engine.emit("heard", { by: self.id, pickup: event.detail.pickup, at: engine.tick });
}
export function update(self: Entity): void {}
