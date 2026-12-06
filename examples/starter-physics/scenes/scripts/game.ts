// Physics toy (starter template `physics`, decision 0671).
// Roll the ball through the course to the goal before time runs out: down ramps, over
// seesaws that tip once the ball is past their hinge, through hanging flaps and off spring
// pads at the bottom of pits. Falling off the course, or sitting stuck in a pit, costs a
// life and puts the ball back at the last flat it rested on. Pickups add score.
//
// Keys: arrows or A/D push the ball (in the air too), R restarts after a win or loss, F1
// toggles the autopilot (the tests use it to prove the course can be won).
//
// The course, the art and the numbers live in the CONFIG block below; `game_make` rewrites
// only that block (from brief.json), so changes elsewhere in this file are kept.
// The engine's physics moves the ball, seesaws, flaps and pads (Rapier, 2D); everything
// else that changes during play lives in self.state (snapshots and the state hash).
// One tile is one meter. Rows of the map go top to bottom; row r covers y = H-1-r .. H-r.

// BEGIN GAME CONFIG
const CONFIG: any = {
  "art": {
    "goal": {
      "color": [0.9, 0.75, 0.3],
      "kind": "shape"
    },
    "pickup": {
      "color": [1.0, 0.8, 0.3],
      "kind": "shape"
    },
    "plank": {
      "color": [0.62, 0.45, 0.3],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.8, 1.0],
      "kind": "shape"
    },
    "spring": {
      "color": [0.45, 0.95, 0.5],
      "kind": "shape"
    }
  },
  "ballRadius": 0.35,
  "bounce": 0.2,
  "colors": {
    "accent": [0.209, 0.807, 1.0],
    "background": [0.003, 0.004, 0.014]
  },
  "gravity": 12.0,
  "lives": 3,
  "map": [
    "....................................................................",
    "#...................................................................",
    "#.P...*.............................................................",
    "_____\\\\\\.*....|.....................................................",
    "........\\\\\\...|.*...................................................",
    "...........______#.*................................................",
    ".................#........*.........................................",
    ".................#...#___\\\\\\...*......|.............................",
    ".................#sss#......__hhhh....|.*..*......|.................",
    "..................................________hhhh....|.*...............",
    ".............................................._______#.*...........#",
    ".....................................................#...........G.#",
    ".....................................................#...#__________",
    ".....................................................#sss#..........",
    "....................................................................",
    "...................................................................."
  ],
  "maxSpeed": 6.0,
  "push": 1.6,
  "sfx": {
    "bounce": "../assets/sfx/jump.wav",
    "fall": "../assets/sfx/hurt.wav",
    "lost": "../assets/sfx/lose.wav",
    "pickup": "../assets/sfx/coin.wav",
    "won": "../assets/sfx/win.wav"
  },
  "springDamping": 0.0,
  "springStiffness": 220.0,
  "timeLimit": 60.0,
  "title": "Marble Workshop",
  "words": {
    "lose": "GAME OVER",
    "pickups": "STARS",
    "win": "YOU MADE IT"
  }
};
// END GAME CONFIG

// Emits an event and plays the sound CONFIG.sfx names for it (made by sfx_make).
function announce(kind: string, detail?: any): void {
  engine.emit(kind, detail);
  const file = CONFIG.sfx && CONFIG.sfx[kind];
  if (file) engine.playSound(file);
}

type Rgb = [number, number, number];
type Spot = { x: number; y: number };
type Pit = { x0: number; x1: number; padX: number; padTop: number; ledge: number };

const MAP: string[] = CONFIG.map;
const W = MAP[0].length;
const H = MAP.length;
const R: number = CONFIG.ballRadius;
const T = 0.3; // plank thickness
const VIEW_H = 12.5;
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
const ZERO = { x: 0, y: 0, z: 0 };

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const tileAt = (c: number, r: number) => (c < 0 || c >= W || r < 0 || r >= H ? "." : MAP[r][c]);
const turn = (angle: number) => ({ x: 0, y: 0, z: Math.sin(angle / 2), w: Math.cos(angle / 2) });

// A sprite for a slot: the generated picture, or a plain shape in the slot's color.
function sprite(slot: string, x: number, y: number, w: number, h: number, angle = 0, layer = 1, tint: Rgb = [1, 1, 1]): any {
  const art = CONFIG.art[slot];
  const k = art.scale ?? 1;
  const t = { translation: { x, y, z: 0 }, rotation: turn(angle), scale: { x: 1, y: 1, z: 1 } };
  if (art.kind === "sprite") {
    const e: any = {
      Transform: t,
      Sprite: { image: art.image, color: rgba(tint), size: { x: w * k, y: h * k }, layer },
    };
    if (art.region) e.SpriteRegion = { x: art.region[0], y: art.region[1], width: art.region[2], height: art.region[3] };
    return e;
  }
  const round = slot === "player" || slot === "pickup";
  return {
    Transform: t,
    Sprite: {
      image: round ? "builtin:circle" : "builtin:white",
      color: rgba([art.color[0] * tint[0], art.color[1] * tint[1], art.color[2] * tint[2]]),
      size: { x: w * k, y: h * k },
      layer,
    },
  };
}

function box(hx: number, hy: number, friction = 0.9, density = 1, restitution = 0): any {
  return { density, friction, restitution, sensor: false, shape: { Cuboid: { half_extents: { x: hx, y: hy, z: 0.5 } } } };
}

function body(kind: string, lock = false): any {
  return { kind, gravity_scale: 1, linear_damping: 0, angular_damping: 0.5, lock_rotations: lock };
}

function spawn(s: any, components: any, name: string): number {
  const id = engine.spawn(components, name).id;
  s.spawned.push(id);
  return id;
}

export function start(self: Entity): void {
  setup(self.state);
}

// Builds the course from the map: one body per run of planks, ramp, seesaw or pad.
function setup(s: any): void {
  s.spawned = [];
  s.pickups = [] as { x: number; y: number; id: number }[];
  s.pits = [] as Pit[];
  s.flats = [] as Spot[];
  s.score = 0;
  s.lives = CONFIG.lives;
  s.result = "playing";
  s.auto = s.auto ?? false;
  s.time = CONFIG.timeLimit;
  s.stuck = 0;
  const seen: boolean[] = new Array(W * H).fill(false);
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      if (seen[r * W + c]) continue;
      const x = c + 0.5;
      const y = H - 1 - r + 0.5;
      if (ch === "_" || ch === "h" || ch === "s") {
        let n = 0;
        while (tileAt(c + n, r) === ch) seen[r * W + c + n++] = true;
        const cx = c + n / 2;
        const cy = H - r - T / 2;
        if (ch === "_") {
          const e = sprite("plank", cx, cy, n, T);
          e.Collider = box(n / 2, T / 2);
          spawn(s, e, "plank");
          s.flats.push({ x: c + Math.min(1, n / 2), y: H - r + R });
        } else if (ch === "h") seesaw(s, cx, cy, n);
        else pad(s, c, r, n);
      } else if (ch === "\\") ramp(s, c, r, seen);
      else if (ch === "|") {
        let n = 0;
        while (tileAt(c, r + n) === "|") seen[(r + n) * W + c] = true, n++;
        flap(s, x, H - r, n - 0.45);
      } else if (ch === "#") {
        const e = sprite("plank", x, y, 1, 1, 0, 1, [0.6, 0.6, 0.65]);
        e.Collider = box(0.5, 0.5);
        spawn(s, e, "block");
      } else if (ch === "*") {
        s.pickups.push({ x, y, id: spawn(s, sprite("pickup", x, y, 0.6, 0.6, 0, 3), "pickup") });
      } else if (ch === "G") {
        s.goal = { x, y, id: spawn(s, sprite("goal", x, y + 0.5, 2.0, 2.0, 0, 2), "goal") };
      } else if (ch === "P") {
        s.home = { x, y: H - 1 - r + R + 0.05 };
      }
    }
  }
  s.safe = { x: s.home.x, y: s.home.y };
  const b = sprite("player", s.home.x, s.home.y, R * 2, R * 2, 0, 5);
  b.RigidBody = { kind: "Dynamic", gravity_scale: 1, linear_damping: 0.05, angular_damping: 0.2, lock_rotations: false };
  b.Collider = { density: 1, friction: 0.9, restitution: 0.1, sensor: false, shape: { Ball: { radius: R } } };
  b.ContinuousCollision = { enabled: true };
  b.ExternalForce = { force: ZERO, torque: ZERO };
  // Physics writes these back each step only on an entity that has them.
  b.Velocity = ZERO;
  b.AngularVelocity = ZERO;
  s.ball = spawn(s, b, "player");
  s.p = { x: s.home.x, y: s.home.y, vx: 0, vy: 0 };
  const bg = CONFIG.art.background;
  if (bg) {
    const viewW = (VIEW_H * 16) / 9;
    const a = bg.aspect ?? 2;
    const size = Math.max(viewW + W * 0.1 + 1, VIEW_H * Math.max(a, 1) * 1.02);
    const e = sprite("background", 0, H / 2, size, size / Math.max(a, 1), 0, -1, [0.85, 0.85, 0.9]);
    s.bg = spawn(s, e, "background");
  }
  banner(CONFIG.title, 2.5);
  follow(s);
  hud(s);
}

// A run of `\` cells stepping down one row every few cells is one sloped plank, from the
// top-left corner of its first cell to the bottom-right corner of its last.
function ramp(s: any, c0: number, r0: number, seen: boolean[]): void {
  let c = c0;
  let r = r0;
  seen[r * W + c] = true;
  for (;;) {
    if (tileAt(c + 1, r) === "\\") c++;
    else if (tileAt(c + 1, r + 1) === "\\") { c++; r++; }
    else break;
    seen[r * W + c] = true;
  }
  const ax = c0, ay = H - r0;
  const bx = c + 1, by = H - r - 1;
  const len = Math.hypot(bx - ax, by - ay);
  const angle = Math.atan2(by - ay, bx - ax);
  // The plank's top edge is the line A-B: its centre sits half a thickness below it.
  const nx = Math.sin(angle) * (T / 2), ny = -Math.cos(angle) * (T / 2);
  const e = sprite("plank", (ax + bx) / 2 + nx, (ay + by) / 2 + ny, len, T, angle);
  e.Collider = box(len / 2, T / 2);
  spawn(s, e, "ramp");
}

// A plank on a hinge right of its middle: it rests level on its stop, tips right once the
// ball is past the hinge, and comes back level by its own weight.
function seesaw(s: any, cx: number, cy: number, n: number): void {
  const e = sprite("plank", cx, cy, n, T, 0, 1, [0.95, 0.85, 0.7]);
  e.RigidBody = body("Dynamic");
  e.Collider = box(n / 2, T / 2, 0.9, 0.25);
  const hinge = 0.4;
  e.Joint = {
    kind: { Hinge: { axis: { x: 0, y: 0, z: 1 }, min: -0.3, max: 0, motor_speed: 0, motor_force: 0 } },
    anchor: { x: hinge, y: 0, z: 0 },
    other: 0,
    other_anchor: { x: cx + hinge, y: cy, z: 0 },
    collide_connected: false,
  };
  spawn(s, e, "seesaw");
  pivot(s, cx + hinge, cy);
}

// A dot where a hinge holds a plank, drawn over it.
function pivot(s: any, x: number, y: number): void {
  const dot = sprite("plank", x, y, 0.22, 0.22, 0, 4, [0.35, 0.3, 0.3]);
  dot.Sprite.image = "builtin:circle";
  delete dot.SpriteRegion;
  spawn(s, dot, "hinge");
}

// A plank hanging from a hinge at its top; the ball pushes it aside.
function flap(s: any, x: number, top: number, len: number): void {
  const e = sprite("plank", x, top - len / 2, 0.15, len, 0, 2, [0.9, 0.8, 0.65]);
  e.RigidBody = body("Dynamic");
  e.Collider = box(0.075, len / 2, 0.5, 0.3);
  e.Joint = {
    kind: { Hinge: { axis: { x: 0, y: 0, z: 1 }, min: -1.45, max: 1.45, motor_speed: 0, motor_force: 0 } },
    anchor: { x: 0, y: len / 2, z: 0 },
    other: 0,
    other_anchor: { x, y: top, z: 0 },
    collide_connected: false,
  };
  spawn(s, e, "flap");
  pivot(s, x, top);
}

// A spring pad: the pad slides up and down only, and a spring below pushes it up against its
// top stop. The ball landing on it presses it down and is thrown back up.
function pad(s: any, c: number, r: number, n: number): void {
  const w = n - 0.1;
  const cx = c + n / 2;
  const cy = H - r - T / 2;
  const e = sprite("spring", cx, cy, w, T, 0, 2);
  e.RigidBody = body("Dynamic", true);
  e.Collider = box(w / 2, T / 2, 0.9, 0.2, CONFIG.bounce);
  e.Joint = {
    kind: { Slider: { axis: { x: 0, y: 1, z: 0 }, min: -0.7, max: 0, motor_speed: 0, motor_force: 0 } },
    anchor: ZERO,
    other: 0,
    other_anchor: { x: cx, y: cy, z: 0 },
    collide_connected: false,
  };
  const id = spawn(s, e, "spring");
  // The spring's foot: a fixed point one meter below, pushing with a little preload.
  spawn(
    s,
    {
      Transform: { translation: { x: cx, y: cy - 1, z: 0 }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } },
      Collider: { density: 1, friction: 0, restitution: 0, sensor: true, shape: { Ball: { radius: 0.05 } } },
      Joint: {
        kind: { Spring: { rest_length: 1.15, stiffness: CONFIG.springStiffness, damping: CONFIG.springDamping } },
        anchor: ZERO,
        other: id,
        other_anchor: ZERO,
        collide_connected: false,
      },
    },
    "spring-foot",
  );
  // The pit around the pad, for the autopilot: from the wall left of it to the next flat.
  s.pits.push({ x0: c, x1: c + n + 1, padX: cx, padTop: H - r, ledge: H - r + 3 });
}

export function clearBanner(self: Entity): void {
  if (self.state.result === "playing") banner("", 0);
}

function banner(text: string, seconds: number): void {
  const b = engine.find("banner");
  if (!b) return;
  const ui = b.get("UiText")!;
  ui.text = text;
  b.set("UiText", ui);
  if (seconds > 0) engine.after(seconds, clearBanner);
}

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const ui = text.get("UiText")!;
  const auto = s.auto ? "  AUTOPILOT" : "";
  ui.text = `${CONFIG.words.pickups} ${s.score}  LIVES ${s.lives}  TIME ${Math.ceil(s.time)}${auto}`;
  text.set("UiText", ui);
}

function setPos(id: number, x: number, y: number): void {
  const e = engine.entity(id);
  if (!e) return;
  const tr = e.get("Transform")!;
  tr.translation.x = x;
  tr.translation.y = y;
  e.set("Transform", tr);
}

// The camera follows the ball; the background moves slower (parallax).
function follow(s: any): void {
  const cam = engine.find("camera");
  if (!cam) return;
  const halfW = (VIEW_H * 16) / 9 / 2;
  const halfH = VIEW_H / 2;
  const cx = Math.min(Math.max(s.p.x + 2, halfW), Math.max(W - halfW, halfW));
  const cy = Math.min(Math.max(s.p.y, halfH - 1), Math.max(H - halfH, halfH - 1));
  setPos(cam.id, cx, cy);
  if (s.bg) setPos(s.bg, cx * 0.9 + W * 0.05, cy);
}

// Back to the last flat the ball rested on, at rest.
function respawn(s: any): void {
  const e = engine.entity(s.ball);
  if (!e) return;
  const tr = e.get("Transform")!;
  tr.translation = { x: s.safe.x, y: s.safe.y, z: 0 };
  tr.rotation = IDENTITY;
  e.set("Transform", tr);
  e.set("Velocity", ZERO);
  e.set("AngularVelocity", ZERO);
  e.set("MotionSnap", { count: (e.get("MotionSnap")?.count ?? 0) + 1 });
  s.p = { x: s.safe.x, y: s.safe.y, vx: 0, vy: 0 };
  s.stuck = 0;
}

function fall(s: any, why: string): void {
  s.lives -= 1;
  announce("fall", { why, lives: s.lives });
  if (s.lives <= 0) {
    lose(s, CONFIG.words.lose);
    return;
  }
  respawn(s);
  hud(s);
}

function lose(s: any, text: string): void {
  s.result = "lost";
  announce("lost");
  banner(text, 0);
  push(s, 0);
}

function push(s: any, force: number): void {
  const e = engine.entity(s.ball);
  if (e) e.set("ExternalForce", { force: { x: force, y: 0, z: 0 }, torque: ZERO });
}

// Autopilot: a speed to hold, slower before a pit; in a pit, onto the pad, then out over the
// far wall. Returns a push between -1 and 1.
function autopilot(s: any): number {
  const p = s.p;
  let want = 3.0;
  for (const pit of s.pits as Pit[]) {
    if (p.x > pit.x0 - 2 && p.x < pit.x0 && p.y > pit.ledge - 1) want = 1.4;
    else if (p.x >= pit.x0 - 0.2 && p.x < pit.x1 + 0.6 && p.y < pit.ledge - 0.5) {
      // Falling toward the pad: aim at its middle. Rising off it: out to the right.
      want = p.vy < 0 && p.y > pit.padTop + R + 0.2 && !s.bounced ? (pit.padX - p.x) * 2.5 : 2.4;
      if (p.vy > 0 && p.y < pit.padTop + 1) s.bounced = true;
    }
  }
  if (p.vy > -0.1 && p.vy < 0.1 && p.y > (s.safe.y as number) - 0.2) s.bounced = false;
  return Math.max(-1, Math.min(1, (want - p.vx) * 2));
}

export function update(self: Entity): void {
  const s = self.state;
  const dt = engine.dt;
  if (engine.justPressed("autoplay")) {
    s.auto = !s.auto;
    hud(s);
  }
  if (s.result !== "playing") {
    if (engine.justPressed("restart")) {
      for (const id of s.spawned) if (engine.entity(id)) engine.destroy(id);
      engine.cancel();
      setup(s);
      announce("restarted");
    }
    return;
  }

  // Where physics put the ball at the end of the last step.
  const e = engine.entity(s.ball);
  if (!e) return;
  const at = e.get("Transform")!.translation;
  const v = e.get("Velocity") ?? ZERO;
  const p = s.p;
  p.x = at.x;
  p.y = at.y;
  const before = p.vy;
  p.vx = v.x;
  p.vy = v.y;
  // A pad throw: falling a moment ago, now rising fast near a pad.
  if (before < -2 && p.vy > 2) {
    for (const pit of s.pits as Pit[]) if (p.x > pit.x0 - 0.5 && p.x < pit.x1 + 0.5 && p.y < pit.padTop + 1) announce("bounce");
  }

  // Push: the player's stick or the autopilot, never past the top speed.
  let u = s.auto ? autopilot(s) : Math.max(-1, Math.min(1, engine.action("move_x")));
  if ((u > 0 && p.vx > CONFIG.maxSpeed) || (u < 0 && p.vx < -CONFIG.maxSpeed)) u = 0;
  push(s, u * CONFIG.push);

  // A safe place to come back to: resting on a flat, not moving fast.
  for (const f of s.flats as Spot[]) {
    if (p.x >= f.x && p.x < f.x + 1.2 && Math.abs(p.y - f.y) < 0.15 && Math.abs(p.vy) < 0.5) s.safe = { x: f.x + 0.3, y: f.y + 0.05 };
  }

  // Off the course, or stuck low in a pit for three seconds: a life.
  s.stuck = p.y < (s.safe.y as number) - 1.5 && Math.abs(p.vx) + Math.abs(p.vy) < 1.5 ? s.stuck + dt : 0;
  if (p.y < -1 || s.stuck > 3) {
    fall(s, p.y < -1 ? "fall" : "stuck");
    return;
  }

  for (let i = s.pickups.length - 1; i >= 0; i--) {
    const q = s.pickups[i];
    if (Math.abs(q.x - p.x) < 0.7 && Math.abs(q.y - p.y) < 0.8) {
      engine.destroy(q.id);
      s.pickups.splice(i, 1);
      s.score += 1;
      announce("pickup", { score: s.score });
      hud(s);
    }
  }

  if (Math.abs(s.goal.x - p.x) < 0.6 && Math.abs(p.y - (s.goal.y - 0.5 + R)) < 0.6) {
    s.result = "won";
    s.wonTick = engine.tick;
    announce("won", { score: s.score, lives: s.lives, tick: engine.tick });
    banner(CONFIG.words.win, 0);
    push(s, 0);
    hud(s);
    return;
  }

  const shown = Math.ceil(s.time);
  s.time = Math.max(s.time - dt, 0);
  if (Math.ceil(s.time) !== shown) hud(s);
  if (s.time <= 0) {
    lose(s, "TIME UP");
    return;
  }
  follow(s);
}
