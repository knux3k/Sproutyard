// Endless runner (starter template `runner`, decision 0690).
// The hero runs to the right by itself, faster the further it gets. Jump over gaps and
// spikes; stay on the ground under fliers. A fall, spikes or a flier cost a life. Passing the
// finish banner at the stated distance wins; the run then goes on, at top speed, until the
// lives are gone. Pickups add score.
//
// Keys: Space/W/Up jump (hold for a long jump, tap for a hop), R restarts when the run is
// over, F1 toggles the autopilot (the tests use it to prove the distance can be reached).
//
// The level, the art and the numbers live in the CONFIG block below; `game_make` rewrites
// only that block (from brief.json), so changes elsewhere in this file are kept.
// Everything that changes during play lives in self.state (snapshots and the state hash).
// One tile is one meter. Rows of the map go top to bottom; row r covers y = H-1-r .. H-r.
// The map is the way to the banner. Past it the world goes on: the columns from
// CONFIG.loopStart to the banner repeat. Only the columns near the camera have entities.

import * as move from "../kits/platformer/move";

// BEGIN GAME CONFIG
const CONFIG: any = {
  "art": {
    "enemy": {
      "color": [1.0, 0.3, 0.35],
      "kind": "shape"
    },
    "goal": {
      "color": [0.9, 0.75, 0.3],
      "kind": "shape"
    },
    "ground": {
      "color": [0.45, 0.33, 0.22],
      "kind": "shape"
    },
    "pickup": {
      "color": [1.0, 0.8, 0.3],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.8, 1.0],
      "kind": "shape"
    },
    "spikes": {
      "color": [0.85, 0.85, 0.9],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.638, 0.133],
    "background": [0.005, 0.014, 0.01]
  },
  "distance": 300,
  "gravity": 32.0,
  "jumpSpeed": 13.0,
  "lives": 3,
  "loopStart": 182,
  "map": [
    "...............................................................................................................................................................................................................................................................................................................",
    "...............................................................................................................................................................................................................................................................................................................",
    "...............................................................................................................................................................................................................................................................................................................",
    "...............................................................................................................................................................................................................................................................................................................",
    "...............................................................................................................................................................................................................................................................................................................",
    "...............................................................................................................................................................................................................................................................................................................",
    "..................*...............*.............*.............*................*...............*................*...............*.......e...........*...............*...................*.............*.................*.........e...........*..................*...............*.............................",
    "...............................................................................................................................................................................................................................................................................................................",
    "..P..*..*..*..*..^^^..*..*..*........*..*..*.......*..*..*........*..*..*..*...^..*..*..*..........*..*..*..*..^^..*..*..*..*.......*...*.*..*..*..^^^..*..*..*....^^^..*..*..*..*..........*..*..*..^^^..*..*..*..*....^..*..*...*.*..*..*..^^^..*..*..*..*....^^..*..*..*..*......*..*..*..*..*..*..*..*....G",
    "#################################..############..############...#############################....##############################...####################################################....######################################################################################..#############################",
    "#################################..############..############...#############################....##############################...####################################################....######################################################################################..#############################",
    "#################################..############..############...#############################....##############################...####################################################....######################################################################################..#############################"
  ],
  "ramp": 180,
  "sfx": {
    "hurt": "../assets/sfx/hurt.wav",
    "jump": "../assets/sfx/jump.wav",
    "lost": "../assets/sfx/lose.wav",
    "over": "../assets/sfx/lose.wav",
    "pickup": "../assets/sfx/coin.wav",
    "won": "../assets/sfx/win.wav"
  },
  "speedStart": 6.0,
  "speedTop": 11.0,
  "title": "Fox Dash",
  "words": {
    "lose": "GAME OVER",
    "pickups": "ACORNS",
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
type Thing = { x: number; y: number; id: number; c: number };

// The jump is the `platformer` kit's (scenes/kits/platformer/move.ts); these are its numbers
// for this game. The running speed is set every tick from the distance (speedAt).
const MOVE: move.Params = move.params({
  run_speed: CONFIG.speedStart, jump_speed: CONFIG.jumpSpeed, gravity: CONFIG.gravity,
  accel_ground: 60, accel_air: 30, max_fall: 18, jump_cut: 0.55, coyote_seconds: 0.1, buffer_seconds: 0.1,
  wall_slide_speed: 0, wall_jump_y: 0, dash_speed: 0,
});

const MAP: string[] = CONFIG.map;
const W = MAP[0].length; // the banner stands in the last column
const H = MAP.length;
const LOOP = CONFIG.loopStart;
const HW = 0.34; // player half width
const HH = 0.45; // player half height
const EH = 0.4; // flier half size
const VIEW_H = 12.5;
const VIEW_W = (VIEW_H * 16) / 9;
const LEAD = 6.5; // the camera looks this far ahead of the player
const REACH = VIEW_W / 2 + 1.5; // columns this far from the camera have entities
const SAFE_SECONDS = 1; // no second hit this long after one
const FALL_SAFE_SECONDS = 0.5; // and this long after a fall, so the next obstacle still counts
const APEX = CONFIG.jumpSpeed / CONFIG.gravity; // seconds from take-off to the top of a jump
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };

// Where the start is: its column, and the row of the ground under it.
function findStart(): { col: number; row: number } {
  for (let r = 0; r < H; r++) {
    const c = MAP[r].indexOf("P");
    if (c >= 0) return { col: c, row: r + 1 };
  }
  return { col: 0, row: H - 1 };
}
const HOME = findStart();
const GROUND = HOME.row;
const SURFACE = H - GROUND; // y of the ground's top
const HOME_X = HOME.col + 0.5;

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
// World column to map column: the map once, then its last stretch again and again.
const mapCol = (c: number) => (c < 0 ? 0 : c < W ? c : LOOP + ((c - LOOP) % (W - LOOP)));
const tileAt = (c: number, r: number) => (r < 0 || r >= H ? "." : MAP[r][mapCol(c)]);
const rowOf = (y: number) => H - 1 - Math.floor(y);
const solid = (c: number, r: number) => tileAt(c, r) === "#";
const spikes = (c: number) => tileAt(c, GROUND - 1) === "^";
// A column that has to be jumped: no ground, or spikes on it.
const hazard = (c: number) => !solid(c, GROUND) || spikes(c);
// Metres per second at a place: from speedStart up to speedTop over the first `ramp` metres.
const speedAt = (x: number) =>
  CONFIG.speedStart + ((CONFIG.speedTop - CONFIG.speedStart) * Math.min(Math.max(x - HOME_X, 0), CONFIG.ramp)) / CONFIG.ramp;

function sprite(slot: string, x: number, y: number, size: number, layer: number, tint: Rgb = [1, 1, 1]): any {
  const art = CONFIG.art[slot];
  size *= art.scale ?? 1;
  const t = { translation: { x, y, z: 0 }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } };
  if (art.kind === "sprite") {
    const a = art.aspect;
    const e: any = {
      Transform: t,
      Sprite: { image: art.image, color: rgba(tint), size: a >= 1 ? { x: size, y: size / a } : { x: size * a, y: size }, layer },
    };
    if (art.region) e.SpriteRegion = { x: art.region[0], y: art.region[1], width: art.region[2], height: art.region[3] };
    return e;
  }
  const round = slot === "pickup" || slot === "enemy";
  return {
    Transform: t,
    Sprite: {
      image: round ? "builtin:circle" : "builtin:white",
      color: rgba([art.color[0] * tint[0], art.color[1] * tint[1], art.color[2] * tint[2]]),
      size: { x: size, y: size },
      layer,
    },
  };
}

function spawn(s: any, components: any, name: string): number {
  const id = engine.spawn(components, name).id;
  s.spawned.push(id);
  return id;
}

// Spawns what world column c holds. Ground and spikes go with the column; pickups and
// fliers are listed, so the player can meet them.
function addColumn(s: any, c: number): void {
  const ids: number[] = [];
  const x = c + 0.5;
  for (let r = 0; r < H; r++) {
    const ch = tileAt(c, r);
    const y = H - 1 - r + 0.5;
    if (ch === "#") {
      // Surface tiles at full brightness, buried ones darker.
      const tint: Rgb = r > GROUND ? [0.7, 0.7, 0.75] : [1, 1, 1];
      ids.push(engine.spawn(sprite("ground", x, y, 1.0, 1, tint), "ground").id);
    } else if (ch === "^") {
      ids.push(engine.spawn(sprite("spikes", x, y - 0.25, 0.9, 2), "spikes").id);
    } else if (ch === "*") {
      s.pickups.push({ x, y, c, id: engine.spawn(sprite("pickup", x, y, 0.6, 3), "pickup").id });
    } else if (ch === "e") {
      s.fliers.push({ x, y, c, id: engine.spawn(sprite("enemy", x, y, 0.85, 4), "enemy").id });
    }
  }
  s.cols.push({ c, ids });
}

// Removes the leftmost column and what is left of its pickups and fliers.
function dropColumn(s: any): void {
  const col = s.cols.shift();
  for (const id of col.ids) engine.destroy(id);
  for (const list of [s.pickups, s.fliers] as Thing[][]) {
    for (let i = list.length - 1; i >= 0; i--) {
      if (list[i].c === col.c) {
        engine.destroy(list[i].id);
        list.splice(i, 1);
      }
    }
  }
}

// Keeps entities for the columns around the camera, however far the run goes.
function stream(s: any, camX: number): void {
  const last = Math.floor(camX + REACH);
  while (s.next <= last) addColumn(s, s.next++);
  const first = Math.floor(camX - REACH);
  while (s.cols.length > 0 && s.cols[0].c < first) dropColumn(s);
}

export function start(self: Entity): void {
  setup(self.state);
}

function setup(s: any): void {
  s.spawned = [];
  s.cols = [] as { c: number; ids: number[] }[];
  s.pickups = [] as Thing[];
  s.fliers = [] as Thing[];
  s.score = 0;
  s.lives = CONFIG.lives;
  s.result = "playing";
  s.over = false;
  s.auto = s.auto ?? false;
  s.safeUntil = 0;
  s.faded = false;
  s.shown = 0;
  s.p = { ...move.fresh(), x: HOME_X, y: SURFACE + HH, ground: false, id: 0 };
  s.p.id = spawn(s, sprite("player", s.p.x, s.p.y, 1.0, 5), "player");
  // The banner is always there, so a playtest can head for it.
  const gx = W - 0.5;
  s.goal = { x: gx, id: spawn(s, sprite("goal", gx, SURFACE + 1, 2.0, 2), "goal") };
  const bg = CONFIG.art.background;
  if (bg) {
    // It moves with the camera: the run has no end to scroll towards.
    const a = bg.aspect ?? 2;
    const size = Math.max(VIEW_W + 1, VIEW_H * Math.max(a, 1) * 1.02);
    s.bg = spawn(s, sprite("background", 0, H / 2, size, -1, [0.85, 0.85, 0.9]), "background");
  }
  s.next = Math.floor(s.p.x + LEAD - REACH);
  banner(CONFIG.title, 2.5);
  follow(s);
  hud(s);
}

export function clearBanner(self: Entity): void {
  if (!self.state.over) banner("", 0);
}

function banner(text: string, seconds: number): void {
  const b = engine.find("banner");
  if (!b) return;
  const ui = b.get("UiText")!;
  ui.text = text;
  b.set("UiText", ui);
  if (seconds > 0) engine.after(seconds, clearBanner);
}

const meters = (s: any) => Math.max(Math.floor(s.p.x - HOME_X), 0);

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const ui = text.get("UiText")!;
  const auto = s.auto ? "  AUTOPILOT" : "";
  const to = s.result === "playing" ? ` / ${CONFIG.distance}` : "";
  ui.text = `${CONFIG.words.pickups} ${s.score}  ${meters(s)}${to} M  LIVES ${s.lives}${auto}`;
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

function fade(id: number, alpha: number): void {
  const e = engine.entity(id);
  if (!e) return;
  const sp = e.get("Sprite")!;
  sp.color.a = alpha;
  e.set("Sprite", sp);
}

// The camera runs ahead of the player; the level streams in around it.
function follow(s: any): void {
  const cx = s.p.x + LEAD;
  stream(s, cx);
  const cam = engine.find("camera");
  if (cam) setPos(cam.id, cx, H / 2);
  if (s.bg) setPos(s.bg, cx, H / 2);
}

// Moves the player box one tick along x, then along y, stopping at solid tiles.
function physics(s: any, dt: number): void {
  const p = s.p;
  p.x += p.vx * dt;
  if (p.vx > 0) {
    const r0 = rowOf(p.y + HH - 0.01);
    const r1 = rowOf(p.y - HH + 0.01);
    const c = Math.floor(p.x + HW);
    for (let r = r0; r <= r1; r++) if (solid(c, r)) { p.x = c - HW - 0.001; p.vx = 0; }
  }
  p.y += p.vy * dt;
  p.ground = false;
  if (p.vy <= 0) {
    // Row r covers y = H-1-r .. H-r; ground is stood on at y = H-r.
    const c0 = Math.floor(p.x - HW + 0.01);
    const c1 = Math.floor(p.x + HW - 0.01);
    const r = rowOf(p.y - HH - 0.001);
    for (let c = c0; c <= c1; c++) {
      if (solid(c, r)) {
        p.y = H - r + HH;
        p.vy = 0;
        p.ground = true;
      }
    }
  }
}

// A hit costs a life and gives a moment in which nothing else hurts. After a fall the run
// goes on from the next plain ground.
function hurt(s: any, why: string): void {
  const p = s.p;
  s.lives -= 1;
  announce("hurt", { why, lives: s.lives });
  if (s.lives <= 0) {
    s.over = true;
    if (s.result === "playing") {
      s.result = "lost";
      announce("lost", { distance: meters(s) });
      banner(CONFIG.words.lose, 0);
    } else {
      announce("over", { distance: meters(s), score: s.score });
      banner(`${meters(s)} M`, 0);
    }
    hud(s);
    return;
  }
  s.safeUntil = engine.tick + Math.round((why === "fall" ? FALL_SAFE_SECONDS : SAFE_SECONDS) / engine.dt);
  s.faded = true;
  fade(p.id, 0.5);
  if (why === "fall") {
    // Three tiles of ground and no spikes close ahead.
    let c = Math.floor(p.x) + 1;
    const plain = (k: number) => solid(k, GROUND) && solid(k + 1, GROUND) && solid(k + 2, GROUND) && !spikes(k) && !spikes(k + 1) && !spikes(k + 2) && !spikes(k + 3);
    for (let n = 0; n < 64 && !plain(c); n++) c++;
    p.x = c + 0.5;
    p.y = SURFACE + HH;
    p.vx = speedAt(p.x);
    p.vy = 0;
  }
  hud(s);
}

// Autopilot: jump so that the top of the jump is over the middle of the next gap or row of
// spikes, and hold the jump while rising. It never jumps without one, so fliers pass above.
function autopilot(s: any, speed: number): boolean {
  const p = s.p;
  if (!p.ground) return p.vy > 0;
  let a = Math.floor(p.x + HW);
  const end = a + 24;
  while (a < end && !hazard(a)) a++;
  if (a >= end) return false;
  let b = a;
  while (b < a + 8 && hazard(b)) b++;
  return p.x >= (a + b) / 2 - APEX * speed;
}

export function update(self: Entity): void {
  const s = self.state;
  const dt = engine.dt;
  if (engine.justPressed("autoplay")) {
    s.auto = !s.auto;
    hud(s);
  }
  if (s.over) {
    if (engine.justPressed("restart")) {
      for (const id of s.spawned) if (engine.entity(id)) engine.destroy(id);
      while (s.cols.length > 0) dropColumn(s);
      engine.cancel();
      setup(s);
      announce("restarted");
    }
    return;
  }

  const p = s.p;
  const speed = speedAt(p.x);
  const held = s.auto ? autopilot(s, speed) : engine.pressed("jump");
  const pressed = s.auto ? held && p.ground : engine.justPressed("jump");

  // Always running; the jump has coyote time, a short input buffer and is lower when let go
  // early (the kit's rules). The ground and the far side of a gap are physics() below.
  move.step(p, { x: 1, held, pressed, dash: false }, { ground: p.ground, wall: 0, ceiling: false }, { ...MOVE, run_speed: speed }, dt);
  if (p.did === "jump") announce("jump");
  physics(s, dt);

  if (s.faded && engine.tick >= s.safeUntil) {
    s.faded = false;
    fade(p.id, 1);
  }
  // A fall always costs a life. Spikes fill the lower half of their tile (as drawn); a flier
  // is a box. Neither hurts in the moment after a hit.
  let why = "";
  if (p.y < -1.5) why = "fall";
  else if (engine.tick >= s.safeUntil) {
    if (spikes(Math.floor(p.x)) && p.y - HH < SURFACE + 0.5) why = "spikes";
    for (const f of s.fliers as Thing[]) {
      if (Math.abs(f.x - p.x) < HW + EH && Math.abs(f.y - p.y) < HH + EH) why = "flier";
    }
  }
  if (why) {
    hurt(s, why);
    if (s.over) return;
  }
  setPos(p.id, p.x, p.y);

  for (let i = s.pickups.length - 1; i >= 0; i--) {
    const q = s.pickups[i];
    if (Math.abs(q.x - p.x) < 0.7 && Math.abs(q.y - p.y) < 0.9) {
      engine.destroy(q.id);
      s.pickups.splice(i, 1);
      s.score += 1;
      announce("pickup", { score: s.score });
      hud(s);
    }
  }

  // The stated distance: the win. The run goes on.
  if (s.result === "playing" && p.x >= s.goal.x) {
    s.result = "won";
    s.wonTick = engine.tick;
    announce("won", { score: s.score, lives: s.lives, tick: engine.tick, distance: CONFIG.distance });
    banner(CONFIG.words.win, 2.5);
    hud(s);
  }
  if (meters(s) !== s.shown) {
    s.shown = meters(s);
    hud(s);
  }
  follow(s);
}
