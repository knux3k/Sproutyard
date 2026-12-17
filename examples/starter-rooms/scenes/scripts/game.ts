// First-person explorer (starter template `rooms`, decision 0742).
// A row of rooms joined by locked doors. Each room has a note that says how to open its door:
// take the key from where it lies, open the chest that holds it, or pull the lever. Open the
// doors one after the other and leave through the exit in the last room.
//
// Keys: WASD or the left stick walk; the mouse, the right stick or the arrow keys look; Shift
// runs; Space jumps; Ctrl or C crouches; E uses what the prompt names. R restarts after a win,
// F1 toggles the autopilot (the tests use it to prove every level can be finished).
//
// This one file is three scripts: the game (entity `game`: the walls, the things, the chain of
// doors, the HUD), the player (scene entity 7, `role: "player"`: the `characters` kit's body
// and eyes and the `interact` kit's prompt) and every thing in a room (spawned by the game
// with `role: "thing"`: it only tells the game it was used). The rooms, the art and the
// numbers live in the CONFIG block below; `game_make` rewrites only that block (from
// brief.json), so changes elsewhere in this file are kept. Everything that changes during
// play lives in self.state (snapshots and the state hash). One tile is one metre; map rows go
// from north (-z) to south (+z); room r is the tiles from column 1 + 8 r (see PITCH).
import * as character from "../kits/characters/character";
import * as interact from "../kits/interact/interact";

// BEGIN GAME CONFIG
const CONFIG: any = {
  "INTERACT": {
    "reach": 2.0
  },
  "PLAYER": {
    "eye": 1.65,
    "run_speed": 6.0,
    "view": "first",
    "walk_speed": 3.5
  },
  "art": {
    "goal": {
      "color": [0.4, 1.0, 0.55],
      "kind": "shape"
    },
    "pickup": {
      "color": [0.95, 0.75, 0.25],
      "kind": "shape"
    },
    "wall": {
      "color": [0.36, 0.34, 0.32],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.638, 0.133],
    "background": [0.007, 0.01, 0.027]
  },
  "map": [
    "#################################",
    "#.......#.......#.......#.......#",
    "#..k..n.#..c....#.o.....#.......#",
    "#.......#....n..#....n..D.......#",
    "#.P.....D.......#.......#...n...#",
    "#.......#.......D...c...#.o....G#",
    "#.o.o...#....o..#.....o.#.......#",
    "#.......#.......#.......#.......#",
    "#################################"
  ],
  "noteSeconds": 4.0,
  "notes": [
    "One door at a time. This room holds the key to the next door.",
    "The key to the next door is in the chest.",
    "The key to the next door is in the chest.",
    "The way out is the arch at the far end."
  ],
  "rooms": 4,
  "sfx": {
    "read": "../assets/sfx/jump.wav",
    "take": "../assets/sfx/coin.wav",
    "unlock": "../assets/sfx/power-up.wav",
    "won": "../assets/sfx/win.wav"
  },
  "title": "Mansion Of Locks",
  "wallHeight": 3.0,
  "words": {
    "lose": "GAME OVER",
    "pickups": "KEYS",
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

const MAP: string[] = CONFIG.map;
const W = MAP[0].length;
const H = MAP.length;
const GAME = 3; // the game entity's scene id
const PITCH = 8; // tiles from one room's west edge to the next one's
const WALL = CONFIG.wallHeight;
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
// The key of each door: a colour and its name, in room order.
const KEYS: { name: string; color: Rgb }[] = [
  { name: "brass", color: [0.95, 0.72, 0.2] },
  { name: "teal", color: [0.2, 0.75, 0.8] },
  { name: "rose", color: [0.9, 0.35, 0.55] },
  { name: "green", color: [0.45, 0.85, 0.3] },
  { name: "violet", color: [0.65, 0.45, 0.95] },
];

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const world = (c: number, r: number) => ({ x: c - (W - 1) / 2, z: r - (H - 1) / 2 });
const roomOf = (c: number) => Math.floor((c - 1) / PITCH);
const tileOf = (x: number, z: number): [number, number] => [Math.round(x + (W - 1) / 2), Math.round(z + (H - 1) / 2)];
const keyOf = (c: number, r: number) => r * W + c;

const unitBox = () => ({
  density: 1, friction: 0.5, restitution: 0, sensor: false, shape: { Cuboid: { half_extents: { x: 0.5, y: 0.5, z: 0.5 } } },
});

// A box with its feet on the floor, `sx` by `sy` by `sz` metres, in `color`.
function box(x: number, z: number, sx: number, sy: number, sz: number, color: Rgb, glow = 0): any {
  const e: any = {
    Transform: { translation: { x, y: sy / 2, z }, rotation: IDENTITY, scale: { x: sx, y: sy, z: sz } },
    Model: { asset: "primitive:cube" },
    Material: { base_color: rgba(color), metallic: 0, roughness: 0.7 },
  };
  if (glow > 0) e.Emissive = { color: rgba(color), intensity: glow };
  return e;
}

// The look of a slot's art as a child of `parent`, `lift` below the parent's middle, scaled by
// `sy` along y (a model wall is a block stretched to the wall's height).
function dress(parent: number, slot: string, lift: number, sy = 1): void {
  const art = CONFIG.art[slot];
  const s = art.scale;
  engine.spawn(
    {
      ChildOf: { parent, translation: { x: 0, y: -lift, z: 0 }, rotation: IDENTITY, scale: { x: s, y: s * sy, z: s } },
      Model: { asset: art.asset },
    },
    slot + "-look",
  );
}

const isModel = (slot: string) => CONFIG.art[slot].kind === "model";
const slotColor = (slot: string): Rgb => (CONFIG.art[slot].kind === "shape" ? CONFIG.art[slot].color : [0.7, 0.7, 0.7]);

// ---------------------------------------------------------------------------------------
// The game entity

export function start(self: Entity): void {
  if (self.state.role === "player") return startPlayer(self);
  if (self.state.role === "thing") return;
  const s = self.state;
  s.auto = s.auto ?? false;
  s.spawned = [] as number[];
  s.home = { x: 0, z: 0 };
  walls(s);
  setup(s);
}

// Walls and pillars: built once, kept across restarts.
function walls(s: any): void {
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      const p = world(c, r);
      if (ch === "P") s.home = p;
      if (ch !== "#" && ch !== "o") continue;
      const tint = 0.78 + 0.1 * (roomOf(c) % 3);
      const e: any = {
        Transform: { translation: { x: p.x, y: WALL / 2, z: p.z }, rotation: IDENTITY, scale: { x: 1, y: WALL, z: 1 } },
        Collider: unitBox(),
      };
      if (ch === "o") e.Transform.scale = { x: 0.8, y: WALL, z: 0.8 };
      if (isModel("wall")) {
        e.Transform.scale = { x: 1, y: 1, z: 1 };
        e.Collider.shape.Cuboid.half_extents = { x: ch === "o" ? 0.4 : 0.5, y: WALL / 2, z: ch === "o" ? 0.4 : 0.5 };
        const id = engine.spawn(e, ch === "#" ? "wall" : "pillar").id;
        dress(id, "wall", WALL / 2, WALL);
        continue;
      }
      const c0 = slotColor("wall");
      e.Model = { asset: "primitive:cube" };
      e.Material = { base_color: rgba([c0[0] * tint, c0[1] * tint, c0[2] * tint]), metallic: 0, roughness: 0.85 };
      engine.spawn(e, ch === "#" ? "wall" : "pillar");
    }
  }
}

// What a new game starts with: every door shut, every key where it lies, nothing read.
function setup(s: any): void {
  const n = CONFIG.rooms;
  s.result = "playing";
  s.room = 0; // how far the doors are open: the room the player has got to
  s.read = [] as boolean[];
  s.has = [] as boolean[]; // the key (or the lever's work) of each room is in hand
  s.rooms = [] as { note: number; item: number; way: string; door: number }[];
  s.things = {} as Record<string, { kind: string; room: number; c: number; r: number }>;
  s.cleared = [] as number[]; // tiles that were a thing or a door and are open floor now
  for (let i = 0; i < n; i++) {
    s.read.push(false);
    s.has.push(false);
    s.rooms.push({ note: 0, item: 0, way: "", door: 0 });
  }
  s.exit = 0;
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      if ("nkclDG".indexOf(ch) >= 0) place(s, ch, c, r);
    }
  }
  s.clearAt = -1;
  banner(CONFIG.title, 32, 2);
}

// Spawns the thing a map letter stands for.
function place(s: any, ch: string, c: number, r: number): void {
  const p = world(c, r);
  const room = roomOf(c);
  const key = KEYS[room % KEYS.length];
  const pick = slotColor("pickup");
  let kind = "";
  let verb = "use";
  let comps: any;
  switch (ch) {
    case "n":
      kind = "note";
      verb = "read";
      comps = box(p.x, p.z, 0.9, 1.3, 0.15, [0.92, 0.88, 0.7], 0.15);
      break;
    case "k":
      kind = "key";
      verb = "take";
      comps = box(p.x, p.z, 0.4, 0.4, 0.4, isModel("pickup") ? pick : key.color, 0.8);
      comps.Transform.translation.y = 0.9;
      break;
    case "c":
      kind = "chest";
      verb = "open";
      comps = box(p.x, p.z, 0.9, 0.55, 0.6, [0.55, 0.36, 0.18]);
      break;
    case "l":
      kind = "lever";
      verb = "pull";
      comps = box(p.x, p.z, 0.35, 0.9, 0.35, [0.55, 0.58, 0.62], 0.2);
      break;
    case "D":
      kind = "door";
      verb = "unlock";
      comps = box(p.x, p.z, 1, WALL, 1, key.color, 0.25);
      break;
    default:
      kind = "exit";
      verb = "leave";
      comps = box(p.x, p.z, 1, 2.6, 0.6, isModel("goal") ? [1, 1, 1] : slotColor("goal"), 1.0);
  }
  if (kind === "key" && isModel("pickup")) {
    // The model is the key; the box is only its collider.
    delete comps.Model;
    delete comps.Material;
    delete comps.Emissive;
  }
  const id = engine.spawn(
    { ...comps, Collider: unitBox(), Script: { path: "scripts/game.ts" }, Tags: { tags: ["usable"] } },
    kind === "exit" ? "goal" : kind,
    { role: "thing", kind, usable: { verb, message: "interact", enabled: true } },
  ).id;
  if (kind === "key" && isModel("pickup")) dress(id, "pickup", 0);
  if (kind === "exit" && isModel("goal")) dress(id, "goal", 1.3);
  s.things[id] = { kind, room, c, r };
  s.spawned.push(id);
  if (kind === "note") s.rooms[room].note = id;
  else if (kind === "door") {
    s.rooms[room].door = id;
  } else if (kind === "exit") s.exit = id;
  else {
    s.rooms[room].item = id;
    s.rooms[room].way = kind === "key" ? "key" : kind === "chest" ? "chest" : "lever";
  }
}

// Shows a message in the banner; it goes after `seconds` (never, for 0).
export function clearBanner(self: Entity): void {
  if (self.state.result === "playing") banner("", 18, 0);
}

function banner(text: string, size: number, seconds: number): void {
  const b = engine.find("banner");
  if (!b) return;
  const ui = b.get("UiText")!;
  ui.text = text;
  ui.size = size;
  b.set("UiText", ui);
  engine.cancel(clearBanner);
  if (seconds > 0) engine.after(seconds, clearBanner);
}

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const ui = text.get("UiText")!;
  let keys = 0;
  let read = 0;
  for (let i = 0; i < CONFIG.rooms; i++) {
    if (s.has[i] && s.room <= i) keys += 1;
    if (s.read[i]) read += 1;
  }
  const auto = s.auto ? "  AUTOPILOT" : "";
  const next = `ROOM ${Math.min(s.room + 1, CONFIG.rooms)}/${CONFIG.rooms}  KEYS ${keys}  NOTES ${read}/${CONFIG.rooms}${auto}`;
  if (ui.text !== next) {
    ui.text = next;
    text.set("UiText", ui);
  }
}

function restart(s: any): void {
  letGo(s);
  for (const id of s.spawned) if (engine.entity(id)) engine.destroy(id);
  s.spawned = [];
  engine.cancel();
  setup(s);
  engine.send(s.player, "reset", { x: s.home.x, z: s.home.z });
  announce("restarted");
}

// Takes the prompt off a thing that is about to be destroyed: a `UiFollow` must not point at an
// entity that is gone (the scene would not load from a snapshot), and the `interact` kit
// retargets it only when something else is in reach.
function letGo(s: any): void {
  const p = engine.find("interact_prompt");
  if (!p || !s.player) return;
  p.patch("UiFollow", { target: s.player });
  p.patch("UiText", { text: "" });
}

// A door is open: its tile is floor, and the player may go on to the next room.
function openDoor(s: any, room: number): void {
  const d = s.rooms[room].door;
  const t = s.things[d];
  letGo(s);
  if (engine.entity(d)) engine.destroy(d);
  s.cleared.push(keyOf(t.c, t.r));
  s.room = Math.max(s.room, room + 1);
  announce("unlock", { room });
}

function used(s: any, id: number): void {
  const t = s.things[id];
  // Two "used" messages for one thing can arrive in the same tick (a key is taken, then used
  // again before the removal shows): the thing is gone, so there is nothing more to do.
  if (!t || s.result !== "playing" || !engine.entity(id)) return;
  const key = KEYS[t.room % KEYS.length];
  const R = s.rooms[t.room];
  switch (t.kind) {
    case "note":
      banner(CONFIG.notes[t.room], 18, CONFIG.noteSeconds);
      if (!s.read[t.room]) {
        s.read[t.room] = true;
        announce("read", { room: t.room });
      }
      break;
    case "key":
      s.has[t.room] = true;
      s.cleared.push(keyOf(t.c, t.r));
      letGo(s);
      engine.destroy(id);
      banner(`You take the ${key.name} key.`, 22, 2);
      announce("take", { room: t.room });
      break;
    case "chest":
      s.has[t.room] = true;
      engine.send(id, "disable", { color: [0.85, 0.65, 0.3] });
      banner(`Inside is the ${key.name} key.`, 22, 2);
      announce("take", { room: t.room });
      break;
    case "lever":
      engine.send(id, "disable", { color: [0.4, 0.9, 0.45] });
      s.has[t.room] = true;
      banner("Something unlocks.", 22, 2);
      openDoor(s, t.room);
      break;
    case "door":
      if (s.has[t.room] && R.way !== "lever") {
        banner("The door unlocks.", 22, 1.5);
        openDoor(s, t.room);
      } else {
        banner(R.way === "lever" ? "It will not move. Look for a lever." : `Locked. It needs the ${key.name} key.`, 22, 2);
      }
      break;
    default:
      s.result = "won";
      s.wonTick = engine.tick;
      announce("won", { tick: engine.tick });
      banner(CONFIG.words.win, 32, 0);
  }
}

export function onMessage(self: Entity, m: Message): void {
  const role = self.state.role;
  if (role === "player") return onPlayerMessage(self, m);
  if (role === "thing") return onThingMessage(self, m);
  if (m.kind === "used") used(self.state, m.detail.thing);
}

export function update(self: Entity): void {
  if (self.state.role === "player") return updatePlayer(self);
  if (self.state.role === "thing") return;
  const s = self.state;
  if (!s.player) {
    const p = engine.find("player");
    if (p) s.player = p.id;
  }
  if (engine.justPressed("autoplay")) s.auto = !s.auto;
  if (s.result !== "playing" && engine.justPressed("restart")) restart(s);
  hud(s);
}

// ---------------------------------------------------------------------------------------
// A thing in a room

function onThingMessage(self: Entity, m: Message): void {
  if (m.kind === "disable") {
    self.state.usable.enabled = false;
    const c = m.detail && m.detail.color;
    if (c) self.patch("Material", { base_color: rgba(c) });
    return;
  }
  if (m.kind === "interact" && self.state.usable.enabled) engine.send(GAME, "used", { thing: self.id });
}

// ---------------------------------------------------------------------------------------
// The player entity

function startPlayer(self: Entity): void {
  self.state.character = { ...CONFIG.PLAYER };
  character.init(self);
  self.state.interact = { ...CONFIG.INTERACT };
  interact.init(self);
  self.state.auto = false;
}

function onPlayerMessage(self: Entity, m: Message): void {
  if (m.kind !== "reset") return;
  const ch = self.state.ch;
  ch.yaw = -90;
  ch.face = -90;
  ch.pitch = 0;
  ch.vx = 0;
  ch.vz = 0;
  self.patch("Transform", { translation: { x: m.detail.x, y: 0.92, z: m.detail.z }, rotation: { x: 0, y: -Math.SQRT1_2, z: 0, w: Math.SQRT1_2 } });
  self.set("CharacterInput", { move_x: 0, move_forward: 0, jump: false });
}

function updatePlayer(self: Entity): void {
  if (engine.justPressed("autoplay")) self.state.auto = !self.state.auto;
  const game = engine.entity(GAME);
  const playing = game !== null && game.state.result === "playing";
  let c = character.pad();
  // The `interact` kit uses things; the character's own ray would use them a second time.
  c.interact = false;
  if (!playing) c = idle();
  else if (self.state.auto) c = autopilot(self, game!.state);
  character.step(self, c);
  interact.update(self);
}

function idle(): character.Pad {
  return { mx: 0, my: 0, sx: 0, sy: 0, lx: 0, ly: 0, run: false, crouch: false, crouch_down: false, jump: false, interact: false };
}

// ---------------------------------------------------------------------------------------
// Autopilot. It does what the notes say: for the room it is in, read the note, then take the
// key, open the chest or pull the lever, then use the door; in the last room use the exit. It
// walks the shortest way over the map's tiles (breadth first; shut doors and things are
// walls), turns to face each step and uses a thing when it is within reach.

type Goal = { id: number; x: number; z: number; c: number; r: number };

function goal(s: any, id: number): Goal | null {
  const t = s.things[id];
  if (!t || !engine.entity(id)) return null;
  const p = world(t.c, t.r);
  return { id, x: p.x, z: p.z, c: t.c, r: t.r };
}

// The thing to use next, or null when there is nothing left to do.
function nextGoal(s: any): Goal | null {
  const room = Math.min(s.room, CONFIG.rooms - 1);
  const R = s.rooms[room];
  if (!s.read[room]) return goal(s, R.note);
  if (s.room >= CONFIG.rooms - 1) return goal(s, s.exit);
  if (R.way === "lever") return goal(s, R.item);
  if (!s.has[room]) return goal(s, R.item);
  return goal(s, R.door);
}

const STEPS: [number, number][] = [
  [1, 0],
  [-1, 0],
  [0, 1],
  [0, -1],
];

// Floor to walk on: open floor, the start, and what was a thing or a door and is gone.
function walkable(s: any, c: number, r: number): boolean {
  if (c < 0 || c >= W || r < 0 || r >= H) return false;
  const ch = MAP[r][c];
  return ch === "." || ch === "P" || s.cleared.indexOf(keyOf(c, r)) >= 0;
}

// The first tile of the shortest walk from tile (c0, r0) to a tile next to `g`, or null when
// it is already next to it.
function firstStep(s: any, c0: number, r0: number, g: Goal): [number, number] | null {
  const next = (c: number, r: number) => STEPS.some(([dc, dr]) => c + dc === g.c && r + dr === g.r);
  if (next(c0, r0)) return null;
  const from = new Map<number, number>();
  const start = keyOf(c0, r0);
  from.set(start, start);
  const queue = [start];
  for (let i = 0; i < queue.length; i++) {
    const k = queue[i];
    const c = k % W;
    const r = Math.floor(k / W);
    for (const [dc, dr] of STEPS) {
      const nk = keyOf(c + dc, r + dr);
      if (!walkable(s, c + dc, r + dr) || from.has(nk)) continue;
      from.set(nk, k);
      if (next(c + dc, r + dr)) {
        // Back up the walk to the tile after the start.
        let at = nk;
        while (from.get(at) !== start) at = from.get(at)!;
        return [at % W, Math.floor(at / W)];
      }
      queue.push(nk);
    }
  }
  return null;
}

function autopilot(self: Entity, s: any): character.Pad {
  const pad = idle();
  const g = nextGoal(s);
  if (!g) return pad;
  const me = self.get("Transform")!.translation;
  const ch = self.state.ch;
  // Close enough: use it (the thing answers the `interact` message as it does a person's).
  if (Math.hypot(g.x - me.x, g.z - me.z) <= 1.5) {
    const ap = self.state.ap ?? (self.state.ap = { last: -100 });
    if (engine.tick - ap.last >= 12) {
      ap.last = engine.tick;
      engine.send(g.id, "interact", { by: self.id, verb: "" });
    }
    return pad;
  }
  const [c0, r0] = tileOf(me.x, me.z);
  // Next to the thing but a little too far from it: walk straight at it.
  const step = firstStep(s, c0, r0, g) ?? [g.c, g.r];
  const to = world(step[0], step[1]);
  const dx = to.x - me.x;
  const dz = to.z - me.z;
  // Face the step: forward is -sin(yaw), -cos(yaw) in x and z.
  ch.yaw = (Math.atan2(-dx, -dz) * 180) / Math.PI;
  ch.pitch = 0;
  pad.my = 1;
  return pad;
}
