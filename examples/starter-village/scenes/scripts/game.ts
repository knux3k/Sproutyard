// Village game (starter template `village`, decision 0748).
// A top-down role-playing game on tile maps. Talk to the villager in the town, take their
// request, fetch what they ask for from the field and bring it back.
//
// Keys: arrows or WASD walk, and walking into the villager talks. Space or pad South goes on
// in a conversation; the arrows or the d-pad and Enter pick an answer. R restarts after a
// win, F1 toggles the autopilot (the tests use it to prove the level can be finished).
//
// The ground and the hedges are two TileMap entities. The conversation is the `dialogue`
// kit's (the text TALK below; panels in the scene), the three steps of the quest are the
// `quests` kit's. Both keep their state in this entity's `self.state`, so saves and the state
// hash see them. The level, the art and the numbers live in the CONFIG block below; `game_make`
// rewrites only that block (from brief.json), so changes elsewhere in this file are kept.
import * as dialogue from "../kits/dialogue/dialogue";
import * as quests from "../kits/quests/quests";

// BEGIN GAME CONFIG
const CONFIG: any = {
  "art": {
    "ground": {
      "color": [0.42, 0.58, 0.34],
      "kind": "shape"
    },
    "pickup": {
      "color": [0.4, 0.9, 0.4],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.8, 1.0],
      "kind": "shape"
    },
    "villager": {
      "color": [1.0, 0.8, 0.4],
      "kind": "shape"
    },
    "wall": {
      "color": [0.2, 0.45, 0.25],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.638, 0.133],
    "background": [0.007, 0.01, 0.027]
  },
  "map": [
    "#############################",
    "#.........#.................#",
    "#.###.###.#.*...........#...#",
    "#.###.###......#..........#.#",
    "#.................##....#...#",
    "#.........#.................#",
    "#.........##.......#.##.....#",
    "#.P...V...#......#..........#",
    "#.........#.................#",
    "#.........#.................#",
    "#.........#...*..#....*.#...#",
    "#.....###.#.........#.....*.#",
    "#.....###.#.......*...#.....#",
    "#.........#..##.....#.......#",
    "#############################"
  ],
  "need": 5,
  "playerStep": 8,
  "sfx": {
    "accepted": "../assets/sfx/power-up.wav",
    "pickup": "../assets/sfx/coin.wav",
    "talk": "../assets/sfx/jump.wav",
    "won": "../assets/sfx/win.wav"
  },
  "tilePx": 256,
  "title": "The Elders Garden",
  "view": "2d",
  "villager": "Elder",
  "words": {
    "lose": "GAME OVER",
    "pickups": "HERBS",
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

type Dir = [number, number];
type Mover = { x: number; y: number; dx: number; dy: number; t: number; id: number };
type Rgb = [number, number, number];

const MAP: string[] = CONFIG.map;
const W = MAP[0].length;
const H = MAP.length;
const NEED: number = CONFIG.need;
const DIRS: Dir[] = [
  [1, 0],
  [-1, 0],
  [0, 1],
  [0, -1],
];
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
const THING = CONFIG.words.pickups.toLowerCase();

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const tileAt = (x: number, y: number) => (y < 0 || y >= H || x < 0 || x >= W ? "#" : MAP[y][x]);
const key = (x: number, y: number) => y * W + x;
const world = (x: number, y: number) => ({ x: x - (W - 1) / 2, y: (H - 1) / 2 - y, z: 0 });

// What the villager says. The format is the `dialogue` kit's (see dialogue.ts): a node is
// `== name`, a line `Speaker: words`, a choice `* words -> node`, a condition `[key >= 2]`
// in front of a line, a choice or a jump, and `~ set key = value` an effect on the game
// state. This game keeps `accepted` (the request is taken), `herbs` (picked so far) and
// `handed` (the request is done) there.
const TALK = dialogue.dialogue(
  "scenes/scripts/game.ts (TALK)",
  `
== start
[not accepted] -> ask
[accepted and herbs < ${NEED}] -> waiting
[accepted and herbs >= ${NEED}] -> thanks

== ask
${CONFIG.villager}: Good day, traveller. My garden is bare. Could you bring me ${NEED} ${THING} from the field?
* I will fetch them. -> accept
* Not now. -> later

== accept
~ set accepted = true
${CONFIG.villager}: Thank you. The field is through the gate in the fence.

== later
${CONFIG.villager}: Come back when you can.

== waiting
${CONFIG.villager}: Not enough yet. Keep looking in the field.

== thanks
${CONFIG.villager}: These are just what I needed. The village thanks you!
~ set handed = true
`,
  1,
);
const FILES = { elder: TALK };

// The one quest: talk, gather, come back (the `quests` kit's format, see quests.ts).
const QUEST = {
  list: [
    {
      id: "request",
      title: CONFIG.villager + "'s request",
      steps: [
        { key: "talk", text: "Talk to " + CONFIG.villager },
        { key: "herb", text: "Gather " + THING, need: NEED },
        { key: "return", text: "Bring them back" },
      ],
    },
  ],
  start: ["request"],
};

// Components that draw one slot's art at a tile; `size` is its footprint in tiles.
function body(slot: string, x: number, y: number, size: number, layer: number): any {
  const art = CONFIG.art[slot];
  const t = { translation: world(x, y), rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } };
  if (art.kind === "sprite") {
    const a = art.aspect;
    const e: any = {
      Transform: t,
      Sprite: {
        image: art.image,
        color: rgba([1, 1, 1]),
        size: a >= 1 ? { x: size, y: size / a } : { x: size * a, y: size },
        layer,
      },
    };
    if (art.region) e.SpriteRegion = { x: art.region[0], y: art.region[1], width: art.region[2], height: art.region[3] };
    return e;
  }
  return {
    Transform: t,
    Sprite: { image: "builtin:circle", color: rgba(art.color), size: { x: size, y: size }, layer },
  };
}

// One TileMap over the whole level: `rows` has `symbol` where a tile is, anything else is empty.
function tiles(slot: string, symbol: string, rows: string[], layer: number): any {
  const art = CONFIG.art[slot];
  const image = art.kind === "sprite";
  return {
    Transform: { translation: { x: -W / 2, y: H / 2, z: 0 }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } },
    TileMap: {
      tileset: image ? art.image : "builtin:white",
      tile_size: image ? { width: CONFIG.tilePx, height: CONFIG.tilePx } : { width: 1, height: 1 },
      cell_size: { x: 1, y: 1 },
      depth: 0,
      color: rgba(image ? [1, 1, 1] : art.color),
      palette: [{ symbol, tile: 0, solid: false, one_way: false, flip_x: false, flip_y: false }],
      layers: [{ layer, rows }],
    },
  };
}

function spawn(s: any, components: any, name: string): number {
  const id = engine.spawn(components, name).id;
  s.spawned.push(id);
  return id;
}

export function start(self: Entity): void {
  const s = self.state;
  s.auto = s.auto ?? false;
  // The ground and the hedges are built once and kept across restarts.
  engine.spawn(tiles("ground", "g", MAP.map((r) => "g".repeat(r.length)), 0), "ground");
  engine.spawn(tiles("wall", "#", MAP, 1), "hedges");
  dialogue.init(self, FILES);
  setup(self);
}

function setup(self: Entity): void {
  const s = self.state;
  s.spawned = [];
  s.herbs = [] as { x: number; y: number; id: number }[];
  s.collected = 0;
  s.result = "playing";
  s.talking = false;
  s.reported = false;
  engine.game.set("accepted", false);
  engine.game.set("herbs", 0);
  engine.game.set("handed", false);
  self.state.quests = { ...QUEST };
  quests.init(self);
  for (let y = 0; y < H; y++) {
    for (let x = 0; x < W; x++) {
      const c = MAP[y][x];
      if (c === "*") s.herbs.push({ x, y, id: spawn(s, body("pickup", x, y, 0.6, 2), "pickup") });
      if (c === "V") {
        s.npc = { x, y };
        spawn(s, body("villager", x, y, 0.85, 3), "villager");
      }
      if (c === "P") {
        s.home = { x, y };
        s.player = { x, y, dx: 0, dy: 0, t: 0, id: spawn(s, body("player", x, y, 0.8, 4), "player") } as Mover;
      }
    }
  }
  banner(CONFIG.title, 2.5);
  hud(s);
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

// The line on top: the step the quest is at, with the count while gathering.
function objective(s: any): string {
  if (!engine.game.get("accepted")) return `Talk to ${CONFIG.villager}`;
  if (s.collected < NEED) return `Gather ${THING} ${s.collected}/${NEED}`;
  return `Bring them back to ${CONFIG.villager}`;
}

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const ui = text.get("UiText")!;
  ui.text = objective(s) + (s.auto ? "  AUTO" : "");
  text.set("UiText", ui);
}

// A tile the player can walk on (the villager's tile is talked to, never entered).
function open(x: number, y: number): boolean {
  const c = tileAt(x, y);
  return c !== "#" && c !== "V";
}

function place(m: Mover, step: number): void {
  const e = engine.entity(m.id);
  if (!e) return;
  const tr = e.get("Transform")!;
  const p = world(m.x + (m.dx * m.t) / step, m.y + (m.dy * m.t) / step);
  tr.translation.x = p.x;
  tr.translation.y = p.y;
  e.set("Transform", tr);
}

// Autopilot: breadth-first to the tile beside the villager (until the request is taken, and
// again when every pickup is in), else to the nearest pickup. Next to the villager it walks
// into them, which talks.
function autopilot(self: Entity, m: Mover): Dir | null {
  const s = self.state;
  const talk = !engine.game.get("accepted") || s.herbs.length === 0;
  const targets = new Set<number>();
  if (talk) {
    for (const [dx, dy] of DIRS) if (open(s.npc.x + dx, s.npc.y + dy)) targets.add(key(s.npc.x + dx, s.npc.y + dy));
    if (targets.has(key(m.x, m.y))) return [s.npc.x - m.x, s.npc.y - m.y];
  } else for (const h of s.herbs) targets.add(key(h.x, h.y));
  const from = new Map<number, number>();
  const start = key(m.x, m.y);
  from.set(start, -1);
  const queue = [start];
  for (let i = 0; i < queue.length; i++) {
    const k = queue[i];
    if (targets.has(k) && k !== start) {
      let step = k;
      while (from.get(step) !== start) step = from.get(step)!;
      return [(step % W) - m.x, Math.floor(step / W) - m.y];
    }
    const x = k % W;
    const y = Math.floor(k / W);
    for (const [dx, dy] of DIRS) {
      const n = key(x + dx, y + dy);
      if (from.has(n) || !open(x + dx, y + dy)) continue;
      from.set(n, k);
      queue.push(n);
    }
  }
  return null;
}

// What the player does at a tile centre: a step, or a talk when the way is into the villager.
function choose(self: Entity, m: Mover): Dir | null {
  const s = self.state;
  let d: Dir | null = null;
  if (s.auto) d = autopilot(self, m);
  else {
    const ax = Math.sign(engine.action("move_x"));
    const ay = -Math.sign(engine.action("move_y"));
    if (ax !== 0 && (open(m.x + ax, m.y) || tileAt(m.x + ax, m.y) === "V")) d = [ax, 0];
    else if (ay !== 0 && (open(m.x, m.y + ay) || tileAt(m.x, m.y + ay) === "V")) d = [0, ay];
  }
  if (d && tileAt(m.x + d[0], m.y + d[1]) === "V") {
    s.talking = true;
    announce("talk");
    dialogue.open(self, FILES, "elder");
    return null;
  }
  return d;
}

// A conversation has ended: the state it left says what happened.
function talked(self: Entity): void {
  const s = self.state;
  if (engine.game.get("accepted") && !s.reported) {
    s.reported = true;
    quests.progress(self, "talk", 1);
    announce("accepted");
    hud(s);
  }
  if (engine.game.get("handed")) {
    quests.progress(self, "return", 1);
    if (self.state.quests.run.request.done) win(s);
  }
}

function win(s: any): void {
  s.result = "won";
  s.wonTick = engine.tick;
  announce("won", { tick: engine.tick });
  banner(CONFIG.words.win, 0);
  hud(s);
}

function restart(self: Entity): void {
  const s = self.state;
  dialogue.close(self);
  for (const id of s.spawned) if (engine.entity(id)) engine.destroy(id);
  engine.cancel();
  setup(self);
  announce("restarted");
}

export function onMessage(self: Entity, m: Message): void {
  dialogue.onMessage(self, FILES, m);
}

export function update(self: Entity): void {
  const s = self.state;
  if (engine.justPressed("autoplay")) {
    s.auto = !s.auto;
    hud(s);
  }
  if (s.result !== "playing") {
    if (engine.justPressed("restart")) restart(self);
    return;
  }
  // The autopilot reads lines at once and takes the first answer (the request).
  const d = self.state.dialogue;
  d.cps = s.auto ? 0 : 40;
  d.auto = s.auto ? 0.05 : 0;
  dialogue.update(self, FILES);
  if (s.auto && d.mode === "choices") dialogue.choose(self, FILES, 0);
  if (dialogue.active(self)) return;
  if (s.talking) {
    s.talking = false;
    talked(self);
    if (s.result !== "playing") return;
  }

  const p = s.player as Mover;
  if (p.t === 0) {
    const dir = choose(self, p);
    if (!dir) {
      p.dx = 0;
      p.dy = 0;
    } else {
      p.dx = dir[0];
      p.dy = dir[1];
    }
  }
  if (p.dx !== 0 || p.dy !== 0) {
    p.t += 1;
    if (p.t >= CONFIG.playerStep) {
      p.x += p.dx;
      p.y += p.dy;
      p.t = 0;
    }
  }
  place(p, CONFIG.playerStep);

  if (p.t === 0) {
    const i = s.herbs.findIndex((q: any) => q.x === p.x && q.y === p.y);
    if (i >= 0) {
      const q = s.herbs.splice(i, 1)[0];
      engine.destroy(q.id);
      s.collected += 1;
      engine.game.set("herbs", s.collected);
      quests.progress(self, "herb", 1);
      announce("pickup", { collected: s.collected });
      if (s.collected === NEED) banner("Bring them back to " + CONFIG.villager, 2);
      hud(s);
    }
  }
}
