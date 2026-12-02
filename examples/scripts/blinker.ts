// Lives on a child of the "rack" (examples/inactive.scene.json): counts its turns and its
// switches, and beats on a timer that pauses while it is off (decision 0342).

export function start(self: Entity): void {
  self.state.turns = 0;
  self.state.offs = 0;
  self.state.ons = 0;
  self.state.beats = 0;
  engine.every(0.3, beat);
}

export function beat(self: Entity): void {
  self.state.beats += 1;
}

export function onDisable(self: Entity): void {
  self.state.offs += 1;
}

export function onEnable(self: Entity): void {
  self.state.ons += 1;
}

export function update(self: Entity): void {
  self.state.turns += 1;
}
