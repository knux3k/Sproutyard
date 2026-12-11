// Tower defence (starter template `tower`, decision 0691).
// Enemies leave the gate and walk the path to the base; each one that arrives costs lives.
// Spend gold on towers beside the path: a cheap quick `dart` and a dear slow `cannon` that
// also hurts everything near its target. Kills pay gold, every wave started pays a bonus.
// Stop the last wave to win; lose all lives and the game is lost.
//
// Keys: WASD, arrows or the left stick move the cursor; Space or pad South buys the chosen
// tower on the cursor's tile; Tab or the left trigger switches tower; X or pad West sells the
// tower there; N or the right trigger calls the next wave early. R restarts after a win or
// loss, F1 toggles the autopilot (it buys CONFIG.plan, the stated placement, in order; the
// tests use it to prove the waves can be stopped).
//
// This one file is one script on the entity `game`. The map, the art and the numbers live in
// the CONFIG block below; `game_make` rewrites only that block (from brief.json), so changes
// elsewhere in this file are kept. Everything that changes during play lives in self.state
// (snapshots and the state hash); nothing here uses physics. One tile is one metre; map rows
// go from north (-z) to south (+z). Enemies and towers move and fire in the fixed step.

// BEGIN GAME CONFIG
const CONFIG: any = {
  "ENEMIES": {
    "brute": {
      "hp": 24.0,
      "leak": 3,
      "reward": 30,
      "size": 0.85,
      "speed": 0.95
    },
    "grunt": {
      "hp": 5.0,
      "leak": 1,
      "reward": 9,
      "size": 0.55,
      "speed": 1.5
    },
    "runner": {
      "hp": 3.0,
      "leak": 1,
      "reward": 7,
      "size": 0.4,
      "speed": 2.8
    }
  },
  "TOWERS": {
    "cannon": {
      "cost": 110,
      "damage": 4.0,
      "every": 1.2,
      "range": 3.4,
      "splash": 1.1
    },
    "dart": {
      "cost": 50,
      "damage": 1.0,
      "every": 0.35,
      "range": 3.0
    }
  },
  "art": {
    "enemy": {
      "color": [0.45, 0.9, 0.3],
      "kind": "shape"
    },
    "pickup": {
      "color": [1.0, 0.8, 0.2],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.8, 1.0],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.638, 0.133],
    "background": [0.007, 0.01, 0.027]
  },
  "gold": 180,
  "hpScale": 1.0,
  "lives": 10,
  "map": [
    "..................",
    "..................",
    "S================.",
    "................=.",
    "................=.",
    ".............o..=.",
    "..===============.",
    "..=...............",
    "..=........o......",
    "..=..o............",
    "..=============B..",
    "..................",
    "..o..............."
  ],
  "plan": [
    {
      "c": 4,
      "kind": "dart",
      "r": 8
    },
    {
      "c": 14,
      "kind": "dart",
      "r": 4
    },
    {
      "c": 10,
      "kind": "cannon",
      "r": 9
    },
    {
      "c": 9,
      "kind": "dart",
      "r": 4
    },
    {
      "c": 4,
      "kind": "dart",
      "r": 4
    },
    {
      "c": 12,
      "kind": "cannon",
      "r": 9
    },
    {
      "c": 5,
      "kind": "dart",
      "r": 8
    },
    {
      "c": 15,
      "kind": "dart",
      "r": 4
    },
    {
      "c": 4,
      "kind": "cannon",
      "r": 9
    },
    {
      "c": 2,
      "kind": "dart",
      "r": 4
    },
    {
      "c": 10,
      "kind": "dart",
      "r": 4
    },
    {
      "c": 11,
      "kind": "cannon",
      "r": 9
    }
  ],
  "sellBack": 0.7,
  "sfx": {
    "kill": "../assets/sfx/coin.wav",
    "leak": "../assets/sfx/hurt.wav",
    "lost": "../assets/sfx/lose.wav",
    "place": "../assets/sfx/power-up.wav",
    "won": "../assets/sfx/win.wav"
  },
  "spawnEvery": 0.9,
  "title": "Slime Keep",
  "waveBonus": 30,
  "waveDelay": 6.0,
  "waves": [
    [5, 0, 0],
    [7, 2, 0],
    [9, 4, 1],
    [11, 6, 2],
    [13, 8, 3]
  ],
  "words": {
    "lose": "GAME OVER",
    "pickups": "GOLD COINS",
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
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };
const KINDS = ["dart", "cannon"];

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const world = (c: number, r: number): Spot => ({ x: c - (W - 1) / 2, z: r - (H - 1) / 2 });
const tileAt = (c: number, r: number) => (c < 0 || c >= W || r < 0 || r >= H ? "#" : MAP[r][c]);
const onPath = (ch: string) => ch === "=" || ch === "S" || ch === "B";

// The path from the gate to the base, tile by tile; an enemy's place is a distance along it.
const PATH: Spot[] = (() => {
  const out: [number, number][] = [];
  for (let r = 0; r < H; r++) {
    const c = MAP[r].indexOf("S");
    if (c >= 0) out.push([c, r]);
  }
  const seen = new Set<number>([out[0][1] * W + out[0][0]]);
  for (;;) {
    const [c, r] = out[out.length - 1];
    const next = ([[1, 0], [-1, 0], [0, 1], [0, -1]] as [number, number][])
      .map(([dc, dr]) => [c + dc, r + dr] as [number, number])
      .find(([nc, nr]) => onPath(tileAt(nc, nr)) && !seen.has(nr * W + nc));
    if (!next) break;
    seen.add(next[1] * W + next[0]);
    out.push(next);
  }
  return out.map(([c, r]) => world(c, r));
})();
const LAST = PATH.length - 1;

function along(d: number): Spot {
  const i = Math.min(LAST - 1, Math.max(0, Math.floor(d)));
  const f = Math.min(1, d - i);
  return { x: PATH[i].x + (PATH[i + 1].x - PATH[i].x) * f, z: PATH[i].z + (PATH[i + 1].z - PATH[i].z) * f };
}

const yaw = (dx: number, dz: number) => {
  const a = Math.atan2(dx, dz) / 2;
  return { x: 0, y: Math.sin(a), z: 0, w: Math.cos(a) };
};

// Components that draw one slot's art: a model, or a placeholder shape of `size` metres.
function look(slot: string, size: number, tint: Rgb = [1, 1, 1]): any {
  const art = CONFIG.art[slot];
  if (art.kind === "model") {
    const s = art.scale;
    return { Model: { asset: art.asset }, Transform: { translation: { x: 0, y: 0, z: 0 }, rotation: IDENTITY, scale: { x: s, y: s, z: s } } };
  }
  const c = art.kind === "shape" ? art.color : [0.7, 0.7, 0.7];
  const k = size * (art.scale ?? 1);
  return {
    Model: { asset: "primitive:sphere" },
    Material: { base_color: rgba([c[0] * tint[0], c[1] * tint[1], c[2] * tint[2]]), metallic: 0, roughness: 0.6 },
    Transform: { translation: { x: 0, y: 0, z: 0 }, rotation: IDENTITY, scale: { x: k, y: k, z: k } },
  };
}

// The look as a child of `parent`, `up` metres above its origin.
function dress(parent: number, slot: string, up: number, size: number, tint?: Rgb): void {
  const l = look(slot, size, tint);
  const t = l.Transform;
  delete l.Transform;
  l.ChildOf = { parent, translation: { x: 0, y: up, z: 0 }, rotation: t.rotation, scale: t.scale };
  engine.spawn(l, slot + "-look");
}

const flat = (c: Rgb) => ({ base_color: rgba(c), metallic: 0, roughness: 0.8 });

// Changes part of one entity's component (nothing when it is gone).
function put(id: number, name: string, partial: any): void {
  const e = engine.entity(id);
  if (e) e.patch(name as any, partial);
}

// ---------------------------------------------------------------------------------------

export function start(self: Entity): void {
  const s = self.state;
  s.auto = s.auto ?? false;
  board(s);
  setup(s);
}

// The ground: path tiles, rocks, the gate and the base. Built once, kept across restarts.
function board(s: any): void {
  const bg: Rgb = CONFIG.colors.background;
  const sand: Rgb = [bg[0] * 0.4 + 0.38, bg[1] * 0.4 + 0.32, bg[2] * 0.4 + 0.24];
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      const p = world(c, r);
      if (onPath(ch)) {
        engine.spawn(
          {
            Transform: { translation: { x: p.x, y: 0.015, z: p.z }, rotation: IDENTITY, scale: { x: 0.96, y: 1, z: 0.96 } },
            Model: { asset: "primitive:plane" },
            Material: flat(ch === "=" ? sand : [sand[0] * 0.8, sand[1] * 0.8, sand[2] * 0.8]),
          },
          "path",
        );
      }
      if (ch === "S") {
        engine.spawn(
          {
            Transform: { translation: { x: p.x, y: 0.03, z: p.z }, rotation: IDENTITY, scale: { x: 0.8, y: 1, z: 0.8 } },
            Model: { asset: "primitive:plane" },
            Material: flat([0.9, 0.25, 0.2]),
            Emissive: { color: rgba([1, 0.3, 0.2]), intensity: 0.6 },
          },
          "gate",
        );
      }
      if (ch === "B") {
        const a: Rgb = CONFIG.colors.accent;
        engine.spawn(
          {
            Transform: { translation: { x: p.x, y: 0.45, z: p.z }, rotation: IDENTITY, scale: { x: 0.8, y: 0.9, z: 0.8 } },
            Model: { asset: "primitive:cube" },
            Material: flat(a),
            Emissive: { color: rgba(a), intensity: 0.8 },
          },
          "base",
        );
      }
      if (ch === "o") {
        engine.spawn(
          {
            Transform: { translation: { x: p.x, y: 0.28, z: p.z }, rotation: yaw(c, r), scale: { x: 0.75, y: 0.55, z: 0.7 } },
            Model: { asset: "primitive:cube" },
            Material: flat([0.2, 0.21, 0.26]),
          },
          "rock",
        );
      }
    }
  }
  // The cursor: a tile of light that shows where a tower would go.
  const home = PATH.length > 0 ? CONFIG.plan[0] ?? { c: 1, r: 1 } : { c: 1, r: 1 };
  s.cur = { c: home.c, r: home.r, hold: 0, dx: 0, dz: 0, ok: false };
  const p = world(s.cur.c, s.cur.r);
  s.cursor = engine.spawn(
    {
      Transform: { translation: { x: p.x, y: 0.04, z: p.z }, rotation: IDENTITY, scale: { x: 0.92, y: 1, z: 0.92 } },
      Model: { asset: "primitive:plane" },
      Material: flat([0.3, 1, 0.4]),
      Emissive: { color: rgba([0.3, 1, 0.4]), intensity: 0.7 },
    },
    "cursor",
  ).id;
}

// What a new game starts with: full lives, the first gold, no towers, the first wave coming.
function setup(s: any): void {
  s.result = "playing";
  s.wave = 0;
  s.kills = 0;
  s.lives = CONFIG.lives;
  s.gold = CONFIG.gold;
  s.pick = 0;
  s.foes = [] as { id: number; d: number; hp: number; kind: string }[];
  s.towers = [] as { id: number; c: number; r: number; kind: string; cool: number; paid: number }[];
  s.queue = [] as { tick: number; kind: string }[];
  s.fx = [] as { id: number; until: number; y0: number; from: number }[];
  s.planIdx = 0;
  s.nextWave = engine.tick + Math.round(3 / engine.dt);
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

function hud(s: any): void {
  const text = engine.find("hud");
  if (!text) return;
  const ui = text.get("UiText")!;
  const t = CONFIG.TOWERS[KINDS[s.pick]];
  const auto = s.auto ? "  AUTOPILOT" : "";
  ui.text = `WAVE ${Math.max(1, s.wave)}/${CONFIG.waves.length}  LIVES ${s.lives}  ${CONFIG.words.pickups} ${s.gold}  BUILD ${KINDS[s.pick].toUpperCase()} ${t.cost}  KILLS ${s.kills}${auto}`;
  if (ui.text !== text.get("UiText")!.text) text.set("UiText", ui);
}

function restart(s: any): void {
  for (const f of s.foes) if (engine.entity(f.id)) engine.destroy(f.id);
  for (const t of s.towers) if (engine.entity(t.id)) engine.destroy(t.id);
  for (const x of s.fx) if (engine.entity(x.id)) engine.destroy(x.id);
  engine.cancel();
  setup(s);
  announce("restarted");
}

// ---------------------------------------------------------------------------------------
// Towers

const towerAt = (s: any, c: number, r: number) => s.towers.findIndex((t: any) => t.c === c && t.r === r);

function canBuy(s: any, c: number, r: number, kind: string): boolean {
  return tileAt(c, r) === "." && towerAt(s, c, r) < 0 && s.gold >= CONFIG.TOWERS[kind].cost;
}

function build(s: any, c: number, r: number, kind: string): boolean {
  if (!canBuy(s, c, r, kind)) return false;
  const T = CONFIG.TOWERS[kind];
  const p = world(c, r);
  const cannon = kind === "cannon";
  const e: any = { Transform: { translation: { x: p.x, y: 0, z: p.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } } };
  const art = CONFIG.art.player;
  const id = engine.spawn(e, kind).id;
  if (art.kind === "model") dress(id, "player", 0, 1, cannon ? [1, 0.8, 0.6] : [1, 1, 1]);
  else {
    const tint: Rgb = cannon ? [1, 0.65, 0.4] : [1, 1, 1];
    const col: Rgb = art.kind === "shape" ? art.color : [0.7, 0.7, 0.7];
    const c3: Rgb = [col[0] * tint[0], col[1] * tint[1], col[2] * tint[2]];
    // A block, a round head and a barrel that turns to the target with the whole tower.
    engine.spawn({ ChildOf: { parent: id, translation: { x: 0, y: 0.22, z: 0 }, rotation: IDENTITY, scale: { x: 0.7, y: 0.44, z: 0.7 } }, Model: { asset: "primitive:cube" }, Material: flat([c3[0] * 0.55, c3[1] * 0.55, c3[2] * 0.55]) }, "tower-base");
    const head = cannon ? 0.62 : 0.46;
    engine.spawn({ ChildOf: { parent: id, translation: { x: 0, y: 0.44 + head / 2, z: 0 }, rotation: IDENTITY, scale: { x: head, y: head, z: head } }, Model: { asset: "primitive:sphere" }, Material: flat(c3) }, "tower-head");
    engine.spawn({ ChildOf: { parent: id, translation: { x: 0, y: 0.44 + head / 2, z: 0.3 }, rotation: IDENTITY, scale: { x: cannon ? 0.26 : 0.12, y: cannon ? 0.26 : 0.12, z: 0.5 } }, Model: { asset: "primitive:cube" }, Material: flat([c3[0] * 0.4, c3[1] * 0.4, c3[2] * 0.4]) }, "tower-barrel");
  }
  s.gold -= T.cost;
  s.towers.push({ id, c, r, kind, cool: 0, paid: T.cost });
  announce("place", { kind, c, r });
  return true;
}

function sell(s: any, c: number, r: number): void {
  const i = towerAt(s, c, r);
  if (i < 0) return;
  const t = s.towers[i];
  s.gold += Math.floor(t.paid * CONFIG.sellBack);
  if (engine.entity(t.id)) engine.destroy(t.id);
  s.towers.splice(i, 1);
  announce("sell", { kind: t.kind });
}

// ---------------------------------------------------------------------------------------
// Enemies

function spawnFoe(s: any, kind: string): void {
  const E = CONFIG.ENEMIES[kind];
  const k = E.size / 0.55;
  const p = along(0);
  const id = engine.spawn(
    { Transform: { translation: { x: p.x, y: E.size / 2, z: p.z }, rotation: IDENTITY, scale: { x: k, y: k, z: k } } },
    "foe-" + kind,
  ).id;
  const tint: Rgb = kind === "runner" ? [1, 0.85, 0.4] : kind === "brute" ? [0.7, 0.45, 0.45] : [1, 1, 1];
  dress(id, "enemy", 0, 0.55, tint);
  // Hit points grow a little with the wave, so the same towers are not enough forever.
  const hp = E.hp * CONFIG.hpScale * (1 + 0.12 * (s.wave - 1));
  s.foes.push({ id, d: 0, hp, kind });
}

function effect(s: any, id: number, ticks: number, y0: number): void {
  s.fx.push({ id, until: engine.tick + ticks, y0, from: engine.tick });
}

function shoot(s: any, t: any, tp: Spot, target: any, tq: Spot): void {
  const T = CONFIG.TOWERS[t.kind];
  const dx = tq.x - tp.x;
  const dz = tq.z - tp.z;
  const len = Math.hypot(dx, dz);
  put(t.id, "Transform", { rotation: yaw(dx, dz) });
  const cannon = t.kind === "cannon";
  const th = cannon ? 0.14 : 0.06;
  const col: Rgb = cannon ? [1, 0.6, 0.2] : [1, 0.95, 0.5];
  const id = engine.spawn(
    {
      Transform: { translation: { x: (tp.x + tq.x) / 2, y: 0.75, z: (tp.z + tq.z) / 2 }, rotation: yaw(dx, dz), scale: { x: th, y: th, z: len } },
      Model: { asset: "primitive:cube" },
      Material: flat(col),
      Emissive: { color: rgba(col), intensity: 1.5 },
    },
    "shot",
  ).id;
  engine.destroy(id, cannon ? 0.1 : 0.067);
  target.hp -= T.damage;
  if (T.splash) {
    for (const f of s.foes) {
      if (f === target || f.hp <= 0) continue;
      const p = along(f.d);
      if (Math.hypot(p.x - tq.x, p.z - tq.z) <= T.splash) f.hp -= T.damage * 0.6;
    }
  }
}

// ---------------------------------------------------------------------------------------

export function update(self: Entity): void {
  const s = self.state;
  if (engine.justPressed("autoplay")) s.auto = !s.auto;
  if (s.result !== "playing") {
    if (engine.justPressed("restart")) restart(s);
    hud(s);
    return;
  }
  const tick = engine.tick;
  const dt = engine.dt;
  if (s.auto) autopilot(s);
  else controls(s);

  // The next wave leaves after its countdown, or when called: one enemy every `spawnEvery`.
  if (s.queue.length === 0 && s.wave < CONFIG.waves.length && tick >= s.nextWave) {
    const [grunts, runners, brutes] = CONFIG.waves[s.wave];
    s.wave += 1;
    const every = Math.max(1, Math.round(CONFIG.spawnEvery / dt));
    // Brutes first, so they are the ones the towers meet while the quick ones close in.
    const order: string[] = [];
    for (let i = 0; i < brutes; i++) order.push("brute");
    for (let i = 0; i < Math.max(grunts, runners); i++) {
      if (i < grunts) order.push("grunt");
      if (i < runners) order.push("runner");
    }
    order.forEach((kind, i) => s.queue.push({ tick: tick + i * every, kind }));
    if (s.wave > 1) s.gold += CONFIG.waveBonus;
    s.nextWave = tick + (order.length - 1) * every + Math.round(CONFIG.waveDelay / dt);
    announce("wave", { wave: s.wave });
    banner(`WAVE ${s.wave}`, 1.5);
  }
  while (s.queue.length > 0 && s.queue[0].tick <= tick) spawnFoe(s, s.queue.shift().kind);

  // Enemies walk; the ones that reach the base cost lives.
  for (const f of s.foes) {
    f.d += CONFIG.ENEMIES[f.kind].speed * dt;
    const p = along(f.d);
    const q = along(f.d + 0.3);
    put(f.id, "Transform", { translation: { x: p.x, y: CONFIG.ENEMIES[f.kind].size / 2, z: p.z }, rotation: yaw(q.x - p.x, q.z - p.z) });
  }
  const keep: any[] = [];
  for (const f of s.foes) {
    if (f.d >= LAST) {
      s.lives = Math.max(0, s.lives - CONFIG.ENEMIES[f.kind].leak);
      announce("leak", { lives: s.lives });
      engine.destroy(f.id);
    } else keep.push(f);
  }
  s.foes = keep;

  // Towers fire at the enemy furthest along the path within range.
  for (const t of s.towers) {
    t.cool -= dt;
    if (t.cool > 0) continue;
    const T = CONFIG.TOWERS[t.kind];
    const tp = world(t.c, t.r);
    let target: any = null;
    let tq: Spot = tp;
    for (const f of s.foes) {
      if (f.hp <= 0) continue;
      const p = along(f.d);
      if (Math.hypot(p.x - tp.x, p.z - tp.z) <= T.range && (!target || f.d > target.d)) {
        target = f;
        tq = p;
      }
    }
    if (target) {
      shoot(s, t, tp, target, tq);
      t.cool = T.every;
    }
  }

  // The dead pay out.
  const alive: any[] = [];
  for (const f of s.foes) {
    if (f.hp > 0) {
      alive.push(f);
      continue;
    }
    const E = CONFIG.ENEMIES[f.kind];
    s.gold += E.reward;
    s.kills += 1;
    announce("kill", { enemy: f.id, gold: s.gold });
    const p = along(f.d);
    const coin = engine.spawn(
      { ...(() => { const l = look("pickup", 0.3); return { Model: l.Model, Material: l.Material }; })(),
        Transform: { translation: { x: p.x, y: 0.5, z: p.z }, rotation: IDENTITY, scale: { x: 0.3, y: 0.3, z: 0.3 } },
        Emissive: { color: rgba([1, 0.8, 0.2]), intensity: 1.2 } },
      "coin",
    ).id;
    if (CONFIG.art.pickup.kind === "model") dress(coin, "pickup", 0, 0.3);
    effect(s, coin, 30, 0.5);
    engine.destroy(f.id);
  }
  s.foes = alive;

  // Coins rise and go.
  const fx: any[] = [];
  for (const x of s.fx) {
    if (tick >= x.until) {
      if (engine.entity(x.id)) engine.destroy(x.id);
      continue;
    }
    const e = engine.entity(x.id);
    if (e) e.patch("Transform", { translation: { ...e.get("Transform")!.translation, y: x.y0 + (tick - x.from) * 0.02 } });
    fx.push(x);
  }
  s.fx = fx;

  if (s.lives <= 0) {
    s.result = "lost";
    announce("lost", { wave: s.wave });
    banner(CONFIG.words.lose, 0);
  } else if (s.wave >= CONFIG.waves.length && s.queue.length === 0 && s.foes.length === 0) {
    s.result = "won";
    s.wonTick = tick;
    announce("won", { kills: s.kills, lives: s.lives, tick });
    banner(CONFIG.words.win, 0);
  }
  hud(s);
}

// ---------------------------------------------------------------------------------------
// A person's controls

function controls(s: any): void {
  const cur = s.cur;
  const mx = engine.action("move_x");
  const my = engine.action("move_y");
  let dx = 0;
  let dz = 0;
  if (Math.abs(mx) > 0.5 || Math.abs(my) > 0.5) {
    if (Math.abs(mx) >= Math.abs(my)) dx = mx > 0 ? 1 : -1;
    else dz = my > 0 ? -1 : 1;
  }
  // The first step is at once, then it repeats: slowly, then faster.
  if (dx === 0 && dz === 0) cur.hold = 0;
  else if (dx !== cur.dx || dz !== cur.dz || cur.hold === 0) {
    step(cur, dx, dz);
    cur.hold = 1;
  } else if (++cur.hold > 12 && cur.hold % 5 === 0) step(cur, dx, dz);
  cur.dx = dx;
  cur.dz = dz;
  if (engine.justPressed("switch")) s.pick = (s.pick + 1) % KINDS.length;
  if (engine.justPressed("place")) build(s, cur.c, cur.r, KINDS[s.pick]);
  if (engine.justPressed("sell")) sell(s, cur.c, cur.r);
  if (engine.justPressed("call") && s.queue.length === 0 && s.wave < CONFIG.waves.length) s.nextWave = engine.tick;
  showCursor(s);
}

function step(cur: any, dx: number, dz: number): void {
  cur.c = Math.min(W - 1, Math.max(0, cur.c + dx));
  cur.r = Math.min(H - 1, Math.max(0, cur.r + dz));
}

// The cursor is green where the chosen tower can be bought, red where it cannot.
function showCursor(s: any): void {
  const cur = s.cur;
  const e = engine.entity(s.cursor);
  if (!e) return;
  const p = world(cur.c, cur.r);
  e.patch("Transform", { translation: { x: p.x, y: 0.04, z: p.z } });
  const ok = canBuy(s, cur.c, cur.r, KINDS[s.pick]);
  if (ok !== cur.ok) {
    cur.ok = ok;
    const c: Rgb = ok ? [0.3, 1, 0.4] : [1, 0.3, 0.3];
    e.patch("Material", { base_color: rgba(c) });
    e.patch("Emissive", { color: rgba(c) });
  }
}

// Autopilot: buys CONFIG.plan, the stated placement, in order as soon as the gold is there,
// and leaves the waves to their countdown. The cursor goes to each tile as it buys.
function autopilot(s: any): void {
  const next = CONFIG.plan[s.planIdx];
  if (next) {
    s.pick = KINDS.indexOf(next.kind);
    s.cur.c = next.c;
    s.cur.r = next.r;
    if (build(s, next.c, next.r, next.kind)) s.planIdx += 1;
  }
  showCursor(s);
}
