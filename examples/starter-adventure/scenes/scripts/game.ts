// Third-person adventure (starter template `adventure`, decision 0744).
// Walk a knight through a few rooms: keys open the locked doors of their colour, plates lower
// the gate when every one of them is pressed, a low wall in a doorway is jumped, and the
// goal in the last room wins. Coins are there to collect.
//
// Keys: WASD, arrows or the left stick walk relative to the camera; Shift or the left stick's
// click runs; Space or pad South jumps; the mouse or the right stick turns the camera. R
// restarts after a win, F1 toggles the autopilot (the tests use it to prove the level can be
// won).
//
// This one file is two scripts: the game (entity `game`: the level, the goal, the HUD) and the
// player (entity `player` of the scene, `role: "player"`). The level is made of kits' parts: the
// player walks with the `characters` kit (third person, the look taken from the `cameras`
// kit's orbit camera) and the knight's clips play through the `locomotion` kit's graph; keys,
// locked doors and coins are the `pickups` kit's scripts, plates and the gate the
// `mechanisms` kit's. The map, the art and the numbers live in the CONFIG block below;
// `game_make` rewrites only that block (from brief.json), so changes elsewhere in this file
// are kept. Everything that changes during play lives in self.state (snapshots and the state
// hash). One tile is CONFIG.tile metres; map rows go from north (-z) to south (+z).
import * as character from "../kits/characters/character";
import { drive } from "../kits/locomotion/locomotion";
import * as inventory from "../kits/pickups/inventory";

// BEGIN GAME CONFIG
const CONFIG: any = {
  "PLAYER": {
    "crouch_eye": 0.85,
    "crouch_height": 1.0,
    "eye": 1.45,
    "height": 1.6,
    "jump_apex_seconds": 0.38,
    "jump_height": 1.0,
    "look_from": "camera",
    "run_speed": 6.5,
    "view": "third",
    "walk_speed": 4.0
  },
  "art": {
    "goal": {
      "color": [0.4, 1.0, 0.7],
      "kind": "shape"
    },
    "pickup": {
      "color": [1.0, 0.8, 0.25],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.55, 0.9],
      "kind": "shape"
    },
    "wall": {
      "color": [0.45, 0.42, 0.4],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.451, 0.063],
    "background": [0.006, 0.004, 0.007]
  },
  "gateSeconds": 1.2,
  "keyColors": {
    "a": [1.0, 0.8, 0.2],
    "b": [0.3, 0.6, 1.0],
    "c": [1.0, 0.35, 0.3]
  },
  "map": [
    "#############",
    "#..*#...#...#",
    "#..b....^...#",
    "#o..#.*.#.*.#",
    "######A###D##",
    "#...#...#...#",
    "#....*a.#...#",
    "#..*#...#..*#",
    "##.#######B##",
    "#...#*.*#...#",
    "#.@.#.G....*#",
    "#...#...#...#",
    "#############"
  ],
  "route": [
    [6, 6],
    [1, 3],
    [3, 2],
    [6, 10]
  ],
  "sfx": {
    "jump": "../assets/sfx/jump.wav",
    "key": "../assets/sfx/power-up.wav",
    "open": "../assets/sfx/door.wav",
    "pickup": "../assets/sfx/coin.wav",
    "won": "../assets/sfx/win.wav"
  },
  "tile": 2.0,
  "title": "Keys of the Old Keep",
  "wallHeight": 2.2,
  "words": {
    "lose": "GAME OVER",
    "pickups": "GEMS",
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
type Spot = { x: number; z: number };

const MAP: string[] = CONFIG.map;
const W = MAP[0].length;
const H = MAP.length;
const T: number = CONFIG.tile;
const WALL_H: number = CONFIG.wallHeight;
const GAME = 3; // the game entity's scene id
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const tileAt = (c: number, r: number) => (c < 0 || c >= W || r < 0 || r >= H ? "#" : MAP[r][c]);
const world = (c: number, r: number): Spot => ({ x: (c - (W - 1) / 2) * T, z: (r - (H - 1) / 2) * T });
const tileOf = (x: number, z: number): [number, number] => [Math.round(x / T + (W - 1) / 2), Math.round(z / T + (H - 1) / 2)];
const isLock = (ch: string) => ch === "A" || ch === "B" || ch === "C";
const box = (hx: number, hy: number, hz: number, sensor = false) => ({
  density: 1, friction: 0.5, restitution: 0, sensor, shape: { Cuboid: { half_extents: { x: hx, y: hy, z: hz } } },
});

// The colour of a slot drawn as a plain shape.
function shapeColor(slot: string): Rgb {
  const art = CONFIG.art[slot];
  return art && art.kind === "shape" ? art.color : [0.7, 0.7, 0.7];
}

// A slot's model as a child of `parent`, feet `lift` metres below the parent's origin.
function dress(parent: number, slot: string, lift: number): void {
  const art = CONFIG.art[slot];
  const s = art.scale;
  engine.spawn(
    { Model: { asset: art.asset }, ChildOf: { parent, translation: { x: 0, y: -lift, z: 0 }, rotation: IDENTITY, scale: { x: s, y: s, z: s } } },
    slot + "-look",
  );
}

// True when a doorway between two floor tiles runs along X (its neighbours west and east are
// open), so a door in it is thin along X.
const alongX = (c: number, r: number) => tileAt(c - 1, r) !== "#" && tileAt(c + 1, r) !== "#";

// ---------------------------------------------------------------------------------------
// The game entity

export function start(self: Entity): void {
  if (self.state.role === "player") return startPlayer(self);
  const s = self.state;
  s.auto = s.auto ?? false;
  walls();
  setup(s);
}

// Walls: built once, kept across restarts. Runs of wall along a row become one box, the
// rest one box per run down a column, so a level is a few dozen bodies, not hundreds.
function walls(): void {
  const done: boolean[] = [];
  const art = CONFIG.art.wall;
  const color = shapeColor("wall");
  const piece = (c0: number, r0: number, c1: number, r1: number) => {
    const a = world(c0, r0);
    const b = world(c1, r1);
    const sx = (c1 - c0 + 1) * T;
    const sz = (r1 - r0 + 1) * T;
    const e: any = {
      Transform: { translation: { x: (a.x + b.x) / 2, y: WALL_H / 2, z: (a.z + b.z) / 2 }, rotation: IDENTITY, scale: { x: sx, y: WALL_H, z: sz } },
      Collider: box(0.5, 0.5, 0.5),
    };
    if (art.kind !== "model") {
      e.Model = { asset: "primitive:cube" };
      e.Material = { base_color: rgba(color), metallic: 0, roughness: 0.85 };
      engine.spawn(e, "wall");
      return;
    }
    engine.spawn(e, "wall");
    // A model per tile, scaled to the tile's height.
    for (let r = r0; r <= r1; r++) {
      for (let c = c0; c <= c1; c++) {
        const p = world(c, r);
        const k = art.scale;
        engine.spawn({ Model: { asset: art.asset }, Transform: { translation: { x: p.x, y: 0, z: p.z }, rotation: IDENTITY, scale: { x: k, y: k, z: k } } }, "wall-look");
      }
    }
  };
  for (let r = 0; r < H; r++) {
    let c = 0;
    while (c < W) {
      if (MAP[r][c] !== "#") {
        c++;
        continue;
      }
      let e = c;
      while (e + 1 < W && MAP[r][e + 1] === "#") e++;
      if (e > c) {
        piece(c, r, e, r);
        for (let k = c; k <= e; k++) done[r * W + k] = true;
      }
      c = e + 1;
    }
  }
  for (let c = 0; c < W; c++) {
    let r = 0;
    while (r < H) {
      if (MAP[r][c] !== "#" || done[r * W + c]) {
        r++;
        continue;
      }
      let e = r;
      while (e + 1 < H && MAP[e + 1][c] === "#" && !done[(e + 1) * W + c]) e++;
      piece(c, r, c, e);
      r = e + 1;
    }
  }
}

// What a new game starts with: every key, coin, door, plate and the gate in place, the player
// at the start.
function setup(s: any): void {
  s.result = "playing";
  s.pieces = [] as number[];
  s.locks = {} as Record<string, number>;
  s.gate = 0;
  s.gateOpen = false;
  s.coinsTotal = 0;
  const plates: Spot[] = [];
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      const p = world(c, r);
      if (ch === "@") s.home = p;
      else if (ch === "G") spawnGoal(s, p);
      else if (ch === "*") {
        s.coinsTotal += 1;
        s.pieces.push(spawnCoin(p));
      } else if (ch === "a" || ch === "b" || ch === "c") s.pieces.push(spawnKey(ch, p));
      else if (isLock(ch)) s.locks[ch] = spawnLock(ch, c, r);
      else if (ch === "D") s.gate = spawnGate(c, r);
      else if (ch === "o") plates.push(p);
      else if (ch === "^") s.pieces.push(spawnHurdle(c, r));
    }
  }
  for (const id of Object.values(s.locks)) s.pieces.push(id as number);
  if (s.gate) s.pieces.push(s.gate);
  // One plate drives the gate's channel itself; several press their own channels and an
  // all-of combiner drives the gate.
  plates.forEach((p, i) => s.pieces.push(spawnPlate(p, plates.length === 1 ? "gate" : `plate${i + 1}`)));
  if (plates.length > 1) {
    const inputs = plates.map((_, i) => `plate${i + 1}`);
    s.pieces.push(engine.spawn({ Script: { path: "kits/mechanisms/combine.ts" }, Tags: { tags: ["mech"] } }, "plates", { combine: { inputs, mode: "all", out: "gate" } }).id);
  }
  placePlayer(s);
  banner(CONFIG.title, 2);
}

function spawnGoal(s: any, p: Spot): void {
  const art = CONFIG.art.goal;
  const e: any = { Transform: { translation: { x: p.x, y: 0.8, z: p.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } } };
  if (art.kind !== "model") {
    e.Model = { asset: "primitive:capsule:0.45:0.5" };
    e.Material = { base_color: rgba(shapeColor("goal")), metallic: 0, roughness: 0.4 };
    e.Emissive = { color: rgba(shapeColor("goal")), intensity: 1.5 };
  }
  const id = engine.spawn(e, "goal").id;
  if (art.kind === "model") dress(id, "goal", 0.8);
  s.goal = p;
  s.pieces.push(id);
}

// A thing the `pickups` kit's pickup script hands to whoever tagged `player` touches it.
function spawnPickup(p: Spot, item: string, name: string, look: any): number {
  const e: any = {
    Transform: { translation: { x: p.x, y: 0.7, z: p.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } },
    Collider: box(0.45, 0.6, 0.45, true),
    Script: { path: "kits/pickups/pickup.ts" },
  };
  const id = engine.spawn(e, name, { pickup: { item, count: 1, tag: "player" } }).id;
  const { scale, ...parts } = look;
  engine.spawn({ ...parts, ChildOf: { parent: id, translation: { x: 0, y: 0, z: 0 }, rotation: IDENTITY, scale } }, name + "-look");
  return id;
}

function spawnCoin(p: Spot): number {
  const art = CONFIG.art.pickup;
  if (art.kind === "model") {
    const id = spawnPickup(p, "coin", "pickup", { Model: { asset: art.asset }, scale: { x: art.scale, y: art.scale, z: art.scale } });
    return id;
  }
  const c = shapeColor("pickup");
  return spawnPickup(p, "coin", "pickup", {
    Model: { asset: "primitive:sphere" },
    Material: { base_color: rgba(c), metallic: 0.6, roughness: 0.3 },
    Emissive: { color: rgba(c), intensity: 0.8 },
    scale: { x: 0.4, y: 0.4, z: 0.4 },
  });
}

function spawnKey(letter: string, p: Spot): number {
  const c: Rgb = CONFIG.keyColors[letter];
  return spawnPickup(p, "key-" + letter, "key-" + letter, {
    Model: { asset: "primitive:cube" },
    Material: { base_color: rgba(c), metallic: 0.5, roughness: 0.3 },
    Emissive: { color: rgba(c), intensity: 1.2 },
    scale: { x: 0.25, y: 0.5, z: 0.25 },
  });
}

// A locked door: a sensor deep enough to be touched from either side, with the `pickups`
// kit's lock script, and the solid slab as its child. The lock switches itself off when the
// holder of its key walks in, and the slab goes with it.
function spawnLock(letter: string, c: number, r: number): number {
  const p = world(c, r);
  const x = alongX(c, r);
  const deep = T / 2 + 0.6;
  const wide = T / 2 - 0.1;
  const id = engine.spawn(
    {
      Transform: { translation: { x: p.x, y: WALL_H / 2, z: p.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } },
      Collider: box(x ? deep : wide, WALL_H / 2, x ? wide : deep, true),
      Script: { path: "kits/pickups/lock.ts" },
    },
    "door-" + letter.toLowerCase(),
    { lock: { item: "key-" + letter.toLowerCase(), count: 1, consume: true, tag: "player" } },
  ).id;
  const color: Rgb = CONFIG.keyColors[letter.toLowerCase()];
  const scale = x ? { x: 0.4, y: WALL_H, z: T } : { x: T, y: WALL_H, z: 0.4 };
  engine.spawn(
    {
      ChildOf: { parent: id, translation: { x: 0, y: 0, z: 0 }, rotation: IDENTITY, scale },
      Collider: box(0.5, 0.5, 0.5),
      Model: { asset: "primitive:cube" },
      Material: { base_color: rgba(color), metallic: 0.3, roughness: 0.5 },
      Emissive: { color: rgba(color), intensity: 0.25 },
    },
    "door-" + letter.toLowerCase() + "-slab",
  );
  return id;
}

// The gate: a kinematic slab the `mechanisms` kit's mover sinks into the floor while channel
// `gate` is on.
function spawnGate(c: number, r: number): number {
  const p = world(c, r);
  const x = alongX(c, r);
  const tall = WALL_H - 0.1;
  const accent: Rgb = CONFIG.colors.accent;
  return engine.spawn(
    {
      Transform: { translation: { x: p.x, y: tall / 2, z: p.z }, rotation: IDENTITY, scale: x ? { x: 0.35, y: tall, z: T } : { x: T, y: tall, z: 0.35 } },
      Collider: box(0.5, 0.5, 0.5),
      RigidBody: { kind: "Kinematic", gravity_scale: 0, linear_damping: 0, angular_damping: 0, lock_rotations: true },
      Model: { asset: "primitive:cube" },
      Material: { base_color: rgba([accent[0] * 0.6, accent[1] * 0.6, accent[2] * 0.6]), metallic: 0.7, roughness: 0.35 },
      Script: { path: "kits/mechanisms/mover.ts" },
      Tags: { tags: ["mech"] },
    },
    "gate",
    { mover: { channel: "gate", offset: { x: 0, y: -(tall + 0.1), z: 0 }, seconds: CONFIG.gateSeconds, ease: "QuadInOut", mode: "follow" } },
  ).id;
}

// A plate: the `mechanisms` kit's switch in button mode (it stays down once pressed).
function spawnPlate(p: Spot, channel: string): number {
  const accent: Rgb = CONFIG.colors.accent;
  return engine.spawn(
    {
      Transform: { translation: { x: p.x, y: 0.05, z: p.z }, rotation: IDENTITY, scale: { x: 1.4, y: 0.1, z: 1.4 } },
      Collider: box(0.5, 3, 0.5, true),
      Model: { asset: "primitive:cube" },
      Material: { base_color: rgba(accent), metallic: 0.2, roughness: 0.5 },
      Emissive: { color: rgba(accent), intensity: 0.6 },
      Script: { path: "kits/mechanisms/switch.ts" },
      Tags: { tags: ["mech"] },
    },
    "plate",
    { switch: { channel, mode: "button", tag: "player" } },
  ).id;
}

// A low wall across a doorway: too high to step over, low enough to jump.
function spawnHurdle(c: number, r: number): number {
  const p = world(c, r);
  const x = alongX(c, r);
  const hy = 0.55;
  return engine.spawn(
    {
      Transform: { translation: { x: p.x, y: hy / 2, z: p.z }, rotation: IDENTITY, scale: x ? { x: 0.4, y: hy, z: T } : { x: T, y: hy, z: 0.4 } },
      Collider: box(0.5, 0.5, 0.5),
      Model: { asset: "primitive:cube" },
      Material: { base_color: rgba(shapeColor("wall")), metallic: 0, roughness: 0.85 },
    },
    "hurdle",
  ).id;
}

// The player is in the scene (entity `player`, with the knight as its child `player-look`), so
// the knight's rig and animation graph are read when the scene loads. A generated player model
// takes the knight's place: drawn as it is, without the clips.
function placePlayer(s: any): void {
  const p = engine.find("player");
  if (!p) return;
  s.player = p.id;
  const P = CONFIG.PLAYER;
  p.patch("Transform", { translation: { x: s.home.x, y: P.height / 2 + 0.02, z: s.home.z }, rotation: IDENTITY });
  p.set("MotionSnap", { count: (p.get("MotionSnap")?.count ?? 0) + 1 });
  engine.send(p, "reset", {});
  const art = CONFIG.art.player;
  const look = engine.find("player-look");
  if (look && art.kind === "model" && look.has("AnimGraph")) {
    // Scripts cannot take a component off, so the knight goes and the model comes in its
    // place, turned the same way; `drive` finds no graph and leaves it still.
    const k = art.scale;
    const at = look.get("ChildOf");
    engine.destroy(look);
    if (at) engine.spawn({ Model: { asset: art.asset }, ChildOf: { ...at, scale: { x: k, y: k, z: k } } }, "player-look");
  }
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
  const p = s.player ? engine.entity(s.player) : null;
  const coins = p ? inventory.count(p, "coin") : 0;
  let keys = "";
  for (const k of ["a", "b", "c"]) if (p && inventory.count(p, "key-" + k) > 0) keys += " " + k.toUpperCase();
  const auto = s.auto ? "  AUTOPILOT" : "";
  const next = `${CONFIG.words.pickups} ${coins}/${s.coinsTotal}${keys ? "  IN HAND:" + keys : ""}${auto}`;
  if (next !== ui.text) {
    ui.text = next;
    text.set("UiText", ui);
  }
}

function restart(s: any): void {
  for (const id of s.pieces) if (engine.entity(id)) engine.destroy(id);
  engine.cancel();
  setup(s);
  announce("restarted");
}

export function onMessage(self: Entity, m: Message): void {
  if (self.state.role === "player") onPlayerMessage(self, m);
}

export function update(self: Entity): void {
  if (self.state.role === "player") return updatePlayer(self);
  const s = self.state;
  if (engine.justPressed("autoplay")) s.auto = !s.auto;
  if (s.result !== "playing") {
    if (engine.justPressed("restart")) restart(s);
    hud(s);
    return;
  }
  // The gate's sound, once, when it starts to sink.
  const gate = s.gate ? engine.entity(s.gate) : null;
  if (gate && !s.gateOpen && gate.state.mover && gate.state.mover.p > 0) {
    s.gateOpen = true;
    announce("open", { door: "gate" });
  }
  const p = s.player ? engine.entity(s.player) : null;
  if (p) {
    const at = p.get("Transform")!.translation;
    const dx = at.x - s.goal.x;
    const dz = at.z - s.goal.z;
    if (dx * dx + dz * dz < 1.0) {
      s.result = "won";
      s.wonTick = engine.tick;
      announce("won", { tick: engine.tick, coins: inventory.count(p, "coin") });
      banner(CONFIG.words.win, 0);
    }
  }
  hud(s);
}

// ---------------------------------------------------------------------------------------
// The player entity

function startPlayer(self: Entity): void {
  self.state.character = CONFIG.PLAYER;
  inventory.init(self);
  character.init(self);
}

function onPlayerMessage(self: Entity, m: Message): void {
  if (m.kind === "reset") {
    // A new game: empty hands, standing still, the autopilot from its first waypoint.
    self.state.inventory = { items: {} };
    self.state.ap = { i: 0 };
    if (self.state.ch) {
      self.state.ch.vx = 0;
      self.state.ch.vz = 0;
    }
    return;
  }
  if (!inventory.onMessage(self, m)) return;
  const item = m.detail && m.detail.item;
  if (m.kind === "pickup") announce(item === "coin" ? "pickup" : "key", { item });
  else if (m.kind === "take") announce("open", { door: item });
}

function updatePlayer(self: Entity): void {
  if (engine.justPressed("autoplay")) self.state.auto = !self.state.auto;
  const game = engine.entity(GAME);
  const playing = game !== null && game.state.result === "playing";
  let c: character.Pad = { mx: 0, my: 0, sx: 0, sy: 0, lx: 0, ly: 0, run: false, crouch: false, crouch_down: false, jump: false, interact: false };
  if (playing && self.state.auto && game) c = autopilot(self, game);
  else if (playing) {
    c.mx = engine.action("move_x");
    c.my = engine.action("move_y");
    c.run = engine.pressed("run");
    c.jump = engine.justPressed("jump");
  }
  const grounded = self.get("CharacterState")?.grounded ?? true;
  character.step(self, c);
  // The engine records the event `jump` itself (character controller): only the sound here.
  if (c.jump && grounded && CONFIG.sfx && CONFIG.sfx.jump) engine.playSound(CONFIG.sfx.jump);
  drive(self);
}

// Autopilot. Walks to each tile of CONFIG.route in turn (keys, plates, then the goal) by a
// breadth-first search over the map, recomputed every tick: a locked door counts as open once
// its key is held (walking in opens it), the gate once it has sunk. It aims at the centre of
// the next tile on the way, slows near the waypoint, and jumps when the next tile is a low
// wall. Its moves are turned into the camera's frame, as a person's stick would be.
function passable(game: Entity, self: Entity, ch: string): boolean {
  if (ch === "#") return false;
  if (isLock(ch)) {
    const lock = engine.entity(game.state.locks[ch]);
    return !lock || !lock.active || inventory.count(self, "key-" + ch.toLowerCase()) > 0;
  }
  if (ch === "D") {
    const gate = engine.entity(game.state.gate);
    return !gate || (gate.state.mover !== undefined && gate.state.mover.p >= 0.99);
  }
  return true;
}

function autopilot(self: Entity, game: Entity): character.Pad {
  const c: character.Pad = { mx: 0, my: 0, sx: 0, sy: 0, lx: 0, ly: 0, run: false, crouch: false, crouch_down: false, jump: false, interact: false };
  const me = self.get("Transform")!.translation;
  const ap = self.state.ap ?? (self.state.ap = { i: 0 });
  const route: number[][] = CONFIG.route;
  // Past a waypoint once within half a metre of its centre.
  while (ap.i < route.length - 1) {
    const w = world(route[ap.i][0], route[ap.i][1]);
    if (Math.hypot(w.x - me.x, w.z - me.z) > 0.5) break;
    ap.i += 1;
  }
  const [tc, tr] = route[Math.min(ap.i, route.length - 1)];
  const [c0, r0] = tileOf(me.x, me.z);
  // Breadth-first from the waypoint back to us, so `next` of our tile is the step to take.
  const goalKey = tr * W + tc;
  const start = r0 * W + c0;
  const next = new Map<number, number>();
  next.set(goalKey, goalKey);
  const queue = [goalKey];
  for (let i = 0; i < queue.length && !next.has(start); i++) {
    const k = queue[i];
    const kc = k % W;
    const kr = Math.floor(k / W);
    for (const [dc, dr] of [[1, 0], [-1, 0], [0, 1], [0, -1]]) {
      const nc = kc + dc;
      const nr = kr + dr;
      const nk = nr * W + nc;
      if (next.has(nk)) continue;
      // The tile we stand on always counts, so a body half in a doorway still finds its way.
      if (nk !== start && !passable(game, self, tileAt(nc, nr))) continue;
      next.set(nk, k);
      queue.push(nk);
    }
  }
  const step = next.get(start);
  if (step === undefined) return c; // the way is shut for now (a gate still sinking)
  const aim = step === start ? goalKey : step;
  const a = world(aim % W, Math.floor(aim / W));
  const dx = a.x - me.x;
  const dz = a.z - me.z;
  const d = Math.hypot(dx, dz);
  if (d < 0.05) return c;
  const last = aim === goalKey;
  const k = (last ? Math.min(1, d / 0.8) : 1) / d;
  // World direction to stick: the inverse of the character kit's turn by the look's yaw.
  const yaw = ((self.state.ch ? self.state.ch.yaw : 0) * Math.PI) / 180;
  const sy = Math.sin(yaw);
  const cy = Math.cos(yaw);
  c.mx = (cy * dx - sy * dz) * k;
  c.my = (-sy * dx - cy * dz) * k;
  // A low wall on the next tile: jump about a metre before its middle.
  const grounded = self.get("CharacterState")?.grounded ?? true;
  if (grounded && tileAt(aim % W, Math.floor(aim / W)) === "^" && d < 1.3) c.jump = true;
  return c;
}
