// Cloudstep: the hero (proof scene, decision 0050). A 3D platformer over floating islands.
// Walking and jumping come from the CharacterController and input actions. This script
// collects seeds, bounces on the spring (it sets the controller's vertical speed), keeps
// checkpoints, respawns after a fall and finishes the run at the beacon.

const FALL_Y = -8;
const SPRING_SPEED = 12;
// Touch: how far the finger goes (fraction of the view) for full speed.
const STICK_X = 0.08;
const STICK_Y = 0.15;

export function start(self: Entity): void {
  self.state.seeds = 0;
  self.state.falls = 0;
  self.state.checkpoint = { x: 0, y: 1.2, z: 0 };
  self.state.result = "running";
  self.state.finishTick = 0;
}

export function onTriggerEnter(self: Entity, other: Entity): void {
  if (self.state.result !== "running") return;
  const at = other.get("Transform")!.translation;
  switch (other.name) {
    case "seed":
      engine.destroy(other);
      self.state.seeds += 1;
      engine.emit("seed", { count: self.state.seeds });
      break;
    case "spring":
      self.set("CharacterState", { grounded: false, vertical_velocity: SPRING_SPEED });
      engine.emit("spring");
      break;
    case "checkpoint":
      if (at.z !== self.state.checkpoint.z) {
        self.state.checkpoint = { x: at.x, y: at.y, z: at.z };
        engine.emit("checkpoint", { z: at.z });
      }
      break;
    case "beacon":
      self.state.result = "won";
      self.state.finishTick = engine.tick;
      engine.emit("won", { seeds: self.state.seeds, falls: self.state.falls, seconds: engine.tick * engine.dt });
      self.set("CharacterInput", { move_x: 0, move_forward: 0, jump: false });
      break;
  }
}

// Phones: a finger on the left half is a stick from where it landed, a finger on the right
// half jumps. Does nothing until a screen is touched, so keys work as before.
function touch(self: Entity): void {
  const count = Math.min(engine.action("touch.count"), 2);
  if (count < 1 && !self.state.touched) return;
  self.state.touched = true;
  if (self.state.result !== "running") return;

  const fingers: { x: number; y: number }[] = [];
  for (let i = 0; i < count; i++) {
    fingers.push({ x: engine.action(`touch.${i}.x`), y: engine.action(`touch.${i}.y`) });
  }
  // The stick finger is the one nearest to where it was, else a new one on the left half.
  const last = self.state.stickAt;
  const far = (f: { x: number; y: number }) => Math.abs(f.x - last.x) + Math.abs(f.y - last.y);
  let stick = last ? fingers.slice().sort((a, b) => far(a) - far(b))[0] : undefined;
  if (!stick || far(stick) > 0.2) {
    stick = fingers.find((f) => f.x < 0.5);
    self.state.stickFrom = stick ?? null;
  }
  self.state.stickAt = stick ?? null;

  const from = self.state.stickFrom;
  const clamp = (v: number) => Math.max(-1, Math.min(1, v));
  const jumpDown = fingers.some((f) => f !== stick && f.x >= 0.5);
  self.set("CharacterInput", {
    move_x: stick && from ? clamp((stick.x - from.x) / STICK_X) : 0,
    move_forward: stick && from ? clamp((from.y - stick.y) / STICK_Y) : 0,
    jump: jumpDown && !self.state.jumpDown,
  });
  self.state.jumpDown = jumpDown;
}

export function update(self: Entity): void {
  touch(self);
  const t = self.get("Transform")!;
  if (t.translation.y < FALL_Y) {
    self.state.falls += 1;
    engine.emit("fell", { falls: self.state.falls });
    t.translation = { ...self.state.checkpoint };
    self.set("Transform", t);
    self.set("CharacterState", { grounded: false, vertical_velocity: 0 });
  }
}
