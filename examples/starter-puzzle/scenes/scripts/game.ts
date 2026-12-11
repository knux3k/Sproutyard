// Grid puzzle (starter template `puzzle`, decision 0738).
// Push every crate onto a target mark. One tile a move; you push the crate in front of you if
// the tile behind it is free, and you cannot pull. A crate in a corner can be undone (Z) or
// the level restarted (R). The solver proved this level: CONFIG.solution is its move list
// (u north, d south, l west, r east) and CONFIG.par its length.
//
// Keys: WASD, arrows or the left stick move one tile (hold to repeat); Z or pad West undoes the
// last move; R restarts; F1 toggles the autopilot, which plays CONFIG.solution (the tests use
// it to prove the level can be won).
//
// This one file is one script on the entity `game`. The map, the art and the numbers live in
// the CONFIG block below; `game_make` rewrites only that block (from brief.json), so changes
// elsewhere in this file are kept. Everything that changes during play lives in self.state
// (snapshots and the state hash); nothing here uses physics. One tile is one metre; map rows
// go from north (-z) to south (+z). Legend: # wall, . floor, t target, * crate, @ start,
// + start on a target.

// BEGIN GAME CONFIG
const CONFIG: any = {
  "art": {
    "pickup": {
      "color": [0.75, 0.5, 0.25],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.8, 1.0],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.078, 0.687],
    "background": [0.003, 0.002, 0.008]
  },
  "difficulty": "normal",
  "map": [
    "##########",
    "#........#",
    "#...#..#*#",
    "#.**@..#.#",
    "#....t.#t#",
    "#....#...#",
    "#..t.#...#",
    "#........#",
    "##########"
  ],
  "moveTicks": 6,
  "par": 47,
  "sfx": {
    "placed": "../assets/sfx/coin.wav",
    "push": "../assets/sfx/jump.wav",
    "won": "../assets/sfx/win.wav"
  },
  "solution": "ruurrrdullllldldurduurrrrrdduullddlllldrrlldldr",
  "targets": 3,
  "title": "Crate Escape",
  "words": {
    "lose": "GAME OVER",
    "pickups": "CRATES",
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
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
const DIRS: { [k: string]: [number, number] } = { u: [0, -1], d: [0, 1], l: [-1, 0], r: [1, 0] };

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const world = (c: number, r: number) => ({ x: c - (W - 1) / 2, z: r - (H - 1) / 2 });
const tileAt = (c: number, r: number) => (c < 0 || c >= W || r < 0 || r >= H ? "#" : MAP[r][c]);
const isTarget = (c: number, r: number) => tileAt(c, r) === "t" || tileAt(c, r) === "+";
const flat = (c: Rgb) => ({ base_color: rgba(c), metallic: 0, roughness: 0.8 });

// Changes part of one entity's component (nothing when it is gone).
function put(id: number, name: string, partial: any): void {
  const e = engine.entity(id);
  if (e) e.patch(name as any, partial);
}

// The look of one slot as a child of `parent`: a model, or a placeholder shape of `size` m.
function dress(parent: number, slot: string, up: number, size: number, shape: string): void {
  const art = CONFIG.art[slot];
  if (art.kind === "model") {
    const k = art.scale;
    engine.spawn({ Model: { asset: art.asset }, ChildOf: { parent, translation: { x: 0, y: up, z: 0 }, rotation: IDENTITY, scale: { x: k, y: k, z: k } } }, slot + "-look");
    return;
  }
  const c: Rgb = art.kind === "shape" ? art.color : [0.7, 0.7, 0.7];
  const k = size * (art.scale ?? 1);
  engine.spawn(
    { Model: { asset: shape }, Material: flat(c), ChildOf: { parent, translation: { x: 0, y: up + k / 2, z: 0 }, rotation: IDENTITY, scale: { x: k, y: k, z: k } } },
    slot + "-look",
  );
}

// ---------------------------------------------------------------------------------------

export function start(self: Entity): void {
  const s = self.state;
  s.auto = s.auto ?? false;
  board(s);
  setup(s);
}

// The ground: walls and the target marks. Built once, kept across restarts.
function board(s: any): void {
  const bg: Rgb = CONFIG.colors.background;
  const accent: Rgb = CONFIG.colors.accent;
  const wallColor: Rgb = [bg[0] * 0.5 + 0.12, bg[1] * 0.5 + 0.12, bg[2] * 0.5 + 0.17];
  const tile: Rgb = [bg[0] * 0.4 + 0.2, bg[1] * 0.4 + 0.19, bg[2] * 0.4 + 0.17];
  s.marks = [] as { c: number; r: number; id: number }[];
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      const p = world(c, r);
      if (ch === "#") {
        engine.spawn({ Transform: { translation: { x: p.x, y: 0.4, z: p.z }, rotation: IDENTITY, scale: { x: 0.98, y: 0.8, z: 0.98 } }, Model: { asset: "primitive:cube" }, Material: flat(wallColor) }, "wall");
        continue;
      }
      engine.spawn({ Transform: { translation: { x: p.x, y: 0.012, z: p.z }, rotation: IDENTITY, scale: { x: 0.96, y: 1, z: 0.96 } }, Model: { asset: "primitive:plane" }, Material: flat(tile) }, "tile");
      if (isTarget(c, r)) {
        const id = engine.spawn(
          { Transform: { translation: { x: p.x, y: 0.03, z: p.z }, rotation: IDENTITY, scale: { x: 0.6, y: 1, z: 0.6 } }, Model: { asset: "primitive:plane" }, Material: flat(accent), Emissive: { color: rgba(accent), intensity: 0.5 } },
          "target",
        ).id;
        s.marks.push({ c, r, id });
      }
    }
  }
}

// What a new game starts with: the crates and the player where the map puts them.
function setup(s: any): void {
  s.result = "playing";
  s.moves = 0;
  s.pushes = 0;
  s.hold = 0;
  s.dir = "";
  s.step = 0;
  s.crates = [] as { id: number; c: number; r: number }[];
  s.undo = [] as { c: number; r: number; crate: number; from: any }[];
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      const p = world(c, r);
      if (ch === "*") {
        const id = engine.spawn({ Transform: { translation: { x: p.x, y: 0, z: p.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } } }, "crate").id;
        dress(id, "pickup", 0, 0.8, "primitive:cube");
        s.crates.push({ id, c, r });
      } else if (ch === "@" || ch === "+") {
        s.pc = c;
        s.pr = r;
      }
    }
  }
  const pp = world(s.pc, s.pr);
  s.player = engine.spawn({ Transform: { translation: { x: pp.x, y: 0, z: pp.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } } }, "player").id;
  dress(s.player, "player", 0, 0.7, "primitive:sphere");
  shade(s);
  banner(CONFIG.title, 2);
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

const crateAt = (s: any, c: number, r: number) => s.crates.findIndex((k: any) => k.c === c && k.r === r);
const left = (s: any) => s.crates.filter((k: any) => !isTarget(k.c, k.r)).length;

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const ui = text.get("UiText")!;
  const auto = s.auto ? "  AUTOPILOT" : "";
  ui.text = `MOVES ${s.moves}  PAR ${CONFIG.par}  PUSHES ${s.pushes}  ${CONFIG.words.pickups} LEFT ${left(s)}${auto}`;
  if (ui.text !== text.get("UiText")!.text) text.set("UiText", ui);
}

function restart(s: any): void {
  for (const k of s.crates) if (engine.entity(k.id)) engine.destroy(k.id);
  if (engine.entity(s.player)) engine.destroy(s.player);
  engine.cancel();
  setup(s);
  announce("restarted");
}

// A crate on a target is a little smaller and its mark goes dim; an open mark glows.
function shade(s: any): void {
  const covered = new Set<number>();
  for (const k of s.crates) {
    const on = isTarget(k.c, k.r);
    if (on) covered.add(k.r * W + k.c);
    const f = on ? 0.88 : 1;
    put(k.id, "Transform", { scale: { x: f, y: f, z: f } });
  }
  for (const m of s.marks) put(m.id, "Emissive", { intensity: covered.has(m.r * W + m.c) ? 0.05 : 0.5 });
}

function place(id: number, c: number, r: number): void {
  const p = world(c, r);
  put(id, "Transform", { translation: { x: p.x, y: 0, z: p.z } });
}

// ---------------------------------------------------------------------------------------
// One move: walk a tile, pushing the crate in front if the tile behind it is free.

function move(s: any, letter: string): boolean {
  const d = DIRS[letter];
  if (!d) return false;
  const nc = s.pc + d[0];
  const nr = s.pr + d[1];
  if (tileAt(nc, nr) === "#") return false;
  const ci = crateAt(s, nc, nr);
  let from: any = null;
  if (ci >= 0) {
    const bc = nc + d[0];
    const br = nr + d[1];
    if (tileAt(bc, br) === "#" || crateAt(s, bc, br) >= 0) return false;
    const k = s.crates[ci];
    from = { c: k.c, r: k.r };
    const was = isTarget(k.c, k.r);
    k.c = bc;
    k.r = br;
    place(k.id, bc, br);
    s.pushes += 1;
    announce("push", { c: bc, r: br });
    if (!was && isTarget(bc, br)) announce("placed", { left: left(s) });
  }
  s.undo.push({ c: s.pc, r: s.pr, crate: ci, from });
  s.pc = nc;
  s.pr = nr;
  s.moves += 1;
  place(s.player, nc, nr);
  put(s.player, "Transform", { rotation: yaw(d[0], d[1]) });
  shade(s);
  if (left(s) === 0) {
    s.result = "won";
    s.wonTick = engine.tick;
    announce("won", { moves: s.moves, par: CONFIG.par });
    banner(CONFIG.words.win, 0);
  }
  return true;
}

function undo(s: any): void {
  const u = s.undo.pop();
  if (!u) return;
  if (u.crate >= 0) {
    const k = s.crates[u.crate];
    k.c = u.from.c;
    k.r = u.from.r;
    place(k.id, k.c, k.r);
    s.pushes -= 1;
  }
  s.pc = u.c;
  s.pr = u.r;
  s.moves -= 1;
  place(s.player, s.pc, s.pr);
  shade(s);
}

const yaw = (dx: number, dz: number) => {
  const a = Math.atan2(dx, dz) / 2;
  return { x: 0, y: Math.sin(a), z: 0, w: Math.cos(a) };
};

// ---------------------------------------------------------------------------------------

export function update(self: Entity): void {
  const s = self.state;
  if (engine.justPressed("autoplay")) s.auto = !s.auto;
  if (engine.justPressed("restart")) {
    restart(s);
    hud(s);
    return;
  }
  if (s.result === "playing") {
    if (s.auto) autopilot(s);
    else controls(s);
  }
  hud(s);
}

// A person's controls: one move at once, then the key repeats while it is held.
function controls(s: any): void {
  const mx = engine.action("move_x");
  const my = engine.action("move_y");
  let dir = "";
  if (Math.abs(mx) > 0.5 || Math.abs(my) > 0.5) {
    if (Math.abs(mx) >= Math.abs(my)) dir = mx > 0 ? "r" : "l";
    else dir = my > 0 ? "u" : "d";
  }
  if (dir === "") s.hold = 0;
  else if (dir !== s.dir || s.hold === 0) {
    move(s, dir);
    s.hold = 1;
  } else if (++s.hold > CONFIG.moveTicks * 2 && s.hold % CONFIG.moveTicks === 0) move(s, dir);
  s.dir = dir;
  if (engine.justPressed("undo")) undo(s);
}

// Autopilot: plays CONFIG.solution, one move every CONFIG.moveTicks.
function autopilot(s: any): void {
  if (engine.tick % CONFIG.moveTicks !== 0) return;
  const m = CONFIG.solution[s.step];
  if (m === undefined) return;
  s.step += 1;
  move(s, m);
}
