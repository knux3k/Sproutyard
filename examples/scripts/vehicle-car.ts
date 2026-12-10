// Vehicle race (PHY-3, decision 0473): the player's car is a `Vehicle` driven by its
// actions (throttle, steer) straight from the input map; this script only counts laps from
// the checkpoint sensors cp0..cp3, in order, and keeps the speed and heading the race's HUD
// and chase camera read. After the finish it holds the brakes through `VehicleInput`.

const LAPS = 3;

export function start(self: Entity): void {
  self.state.yaw = -Math.PI / 2;
  self.state.speed = 0;
  self.state.go = false;
  self.state.next = 0;
  self.state.passed = 0;
  self.state.laps = 0;
  self.state.started = false;
  self.state.finished = false;
}

export function onMessage(self: Entity, m: Message): void {
  if (m.kind === "go") self.state.go = true;
}

export function onTriggerEnter(self: Entity, other: Entity): void {
  const n = other.name;
  if (!n || !n.startsWith("cp") || self.state.finished) return;
  const i = Number(n.slice(2));
  if (i !== self.state.next) return;
  self.state.next = (i + 1) % 4;
  self.state.passed += 1;
  if (i !== 0) return;
  if (self.state.started) {
    self.state.laps += 1;
    engine.emit("lap", { car: "player", lap: self.state.laps });
    if (self.state.laps >= LAPS) {
      self.state.finished = true;
      self.set("VehicleInput", { throttle: 0, brake: 1, steer: 0 });
      engine.send(engine.find("race")!, "finish", { car: "player" });
    }
  }
  self.state.started = true;
}

export function update(self: Entity): void {
  const q = self.get("Transform")!.rotation;
  // Heading of the body's forward (-Z) about +Y, as the race's chase camera wants it.
  const fx = -2 * (q.x * q.z + q.w * q.y);
  const fz = -(1 - 2 * (q.x * q.x + q.y * q.y));
  self.state.yaw = Math.atan2(-fx, -fz);
  self.state.speed = self.get("VehicleState")?.speed ?? 0;
}
