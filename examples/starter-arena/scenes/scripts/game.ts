// Arena shooter (starter template `arena`, decision 0679).
// Survive every wave: enemies come out of the gates in the walls, some chase and bite, some
// keep their distance and shoot. Health packs heal. Clear the last wave to win.
//
// Keys: WASD, arrows or the left stick move; the mouse or the right stick aims; the left mouse
// button, the right trigger or pushing the right stick fires; Space, Shift or pad South
// dodges. R restarts after a win or loss, F1 toggles the autopilot (the tests use it to prove
// the waves can be cleared).
//
// This one file is two scripts: the game (entity `game`: the arena, waves, pickups, HUD) and
// the player (spawned by the game with `role: "player"`). The player is built from kits:
// `topdown` moves and aims it, `weapons` is its gun, `health` its hit points; the enemies run
// the `enemies` kit's own script. The arena, the art and the numbers live in the CONFIG block
// below; `game_make` rewrites only that block (from brief.json), so changes elsewhere in this
// file are kept. Everything that changes during play lives in self.state (snapshots and the
// state hash). One tile is one metre; map rows go from north (-z) to south (+z).
import * as topdown from "../kits/topdown/topdown";
import * as weapon from "../kits/weapons/weapon";
import * as health from "../kits/health/health";

// BEGIN GAME CONFIG
const CONFIG: any = {
  "ENEMY": {
    "chaseHp": 2,
    "shootEvery": 2.2,
    "shootHp": 3,
    "shootRange": 9.0,
    "speed": 2.6,
    "touchEvery": 1.0
  },
  "GUN": {
    "damage": 1,
    "every": 0.16,
    "kind": "projectile",
    "mag": 0,
    "pool": 16,
    "radius": 0.12,
    "range": 30.0,
    "speed": 28.0
  },
  "PLAYER": {
    "dodge_cooldown": 0.6,
    "dodge_seconds": 0.18,
    "dodge_speed": 16.0,
    "hp": 8,
    "speed": 6.0
  },
  "art": {
    "enemy": {
      "color": [1.0, 0.3, 0.35],
      "kind": "shape"
    },
    "pickup": {
      "color": [0.4, 1.0, 0.5],
      "kind": "shape"
    },
    "player": {
      "color": [0.3, 0.8, 1.0],
      "kind": "shape"
    },
    "wall": {
      "color": [0.4, 0.42, 0.48],
      "kind": "shape"
    }
  },
  "colors": {
    "accent": [1.0, 0.078, 0.687],
    "background": [0.003, 0.002, 0.008]
  },
  "map": [
    "########################",
    "#......................#",
    "#...........S..........#",
    "#.....oo........oo.....#",
    "#......o........o......#",
    "#......................#",
    "#....*.................#",
    "#......o........o......#",
    "#.S....o....P...o....S.#",
    "#.................*....#",
    "#......................#",
    "#......o........o......#",
    "#.....oo........oo.....#",
    "#...........S..........#",
    "#......................#",
    "########################"
  ],
  "sfx": {
    "hurt": "../assets/sfx/hurt.wav",
    "kill": "../assets/sfx/hit.wav",
    "lost": "../assets/sfx/lose.wav",
    "pickup": "../assets/sfx/coin.wav",
    "wave": "../assets/sfx/power-up.wav",
    "won": "../assets/sfx/win.wav"
  },
  "spawnEvery": 0.5,
  "title": "Slime Siege",
  "waveDelay": 2.0,
  "waveHeal": 1,
  "waves": [
    [3, 0],
    [4, 1],
    [5, 2],
    [6, 3]
  ],
  "words": {
    "lose": "GAME OVER",
    "pickups": "REPAIR KITS",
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
const GAME = 3; // the game entity's scene id
const BODY_Y = 0.8; // the player's capsule: radius 0.35, straight part 0.9
const ENEMY_Y = 0.65; // an enemy's capsule: radius 0.35, straight part 0.6
const IDENTITY = { x: 0, y: 0, z: 0, w: 1 };

const rgba = (c: Rgb, a = 1) => ({ r: c[0], g: c[1], b: c[2], a });
const tileAt = (c: number, r: number) => (c < 0 || c >= W || r < 0 || r >= H ? "#" : MAP[r][c]);
const world = (c: number, r: number): Spot => ({ x: c - (W - 1) / 2, z: r - (H - 1) / 2 });
const solid = (ch: string) => ch === "#" || ch === "o";

// Components that draw one slot's art with its feet at height `y` below the entity's origin
// (`lift`). Placeholders: walls are boxes, the player and enemies capsules, pickups balls.
function look(slot: string, lift: number, tint: Rgb = [1, 1, 1]): any {
  const art = CONFIG.art[slot];
  if (art.kind === "model") {
    const s = art.scale;
    return { Model: { asset: art.asset }, Transform: { translation: { x: 0, y: -lift, z: 0 }, rotation: IDENTITY, scale: { x: s, y: s, z: s } } };
  }
  const c = art.kind === "shape" ? art.color : [0.7, 0.7, 0.7];
  const shape: any = { wall: "primitive:cube", player: "primitive:capsule:0.35:0.45", enemy: "primitive:capsule:0.35:0.3", pickup: "primitive:sphere" };
  const k = art.scale ?? 1;
  return {
    Model: { asset: shape[slot] },
    Material: { base_color: rgba([c[0] * tint[0], c[1] * tint[1], c[2] * tint[2]]), metallic: 0, roughness: 0.6 },
    Transform: { translation: { x: 0, y: 0, z: 0 }, rotation: IDENTITY, scale: { x: k, y: k, z: k } },
  };
}

// The look as a child of `parent` (so the body's own Transform stays the physics one).
function dress(parent: number, slot: string, lift: number, tint?: Rgb): void {
  const l = look(slot, lift, tint);
  const t = l.Transform;
  delete l.Transform;
  l.ChildOf = { parent, translation: t.translation, rotation: t.rotation, scale: t.scale };
  engine.spawn(l, slot + "-look");
}

const capsule = (r: number, half: number) => ({
  density: 1, friction: 0, restitution: 0, sensor: false, shape: { Capsule: { half_height: half, radius: r } },
});

// ---------------------------------------------------------------------------------------
// The game entity

export function start(self: Entity): void {
  if (self.state.role === "player") return startPlayer(self);
  const s = self.state;
  s.auto = s.auto ?? false;
  arena(s);
  setup(s);
  // The player comes after the navigation area has found its ground, so its body is not
  // baked into the enemies' map as a wall.
  engine.after(0.1, spawnPlayer);
}

// Walls and cover: built once, kept across restarts.
function arena(s: any): void {
  s.gates = [] as Spot[];
  s.packs = [] as Spot[];
  for (let r = 0; r < H; r++) {
    for (let c = 0; c < W; c++) {
      const ch = MAP[r][c];
      const p = world(c, r);
      if (solid(ch)) {
        const l = look("wall", 0, ch === "o" ? [1, 1, 1] : [0.7, 0.7, 0.75]);
        const art = CONFIG.art.wall;
        const tall = ch === "#" ? 1.4 : 1.0;
        const e: any = {
          Transform: { translation: { x: p.x, y: tall / 2, z: p.z }, rotation: IDENTITY, scale: { x: 1, y: tall, z: 1 } },
          Collider: { density: 1, friction: 0.5, restitution: 0, sensor: false, shape: { Cuboid: { half_extents: { x: 0.5, y: 0.5, z: 0.5 } } } },
        };
        if (art.kind === "model") {
          e.Transform.scale = { x: 1, y: 1, z: 1 };
          e.Collider.shape.Cuboid.half_extents = { x: 0.5, y: tall / 2, z: 0.5 };
          const id = engine.spawn(e, ch === "#" ? "wall" : "cover").id;
          dress(id, "wall", tall / 2);
          continue;
        }
        e.Model = l.Model;
        e.Material = l.Material;
        engine.spawn(e, ch === "#" ? "wall" : "cover");
      }
      if (ch === "S") {
        s.gates.push(p);
        // A glowing mark on the floor where enemies come in.
        engine.spawn(
          {
            Transform: { translation: { x: p.x, y: 0.01, z: p.z }, rotation: IDENTITY, scale: { x: 0.9, y: 1, z: 0.9 } },
            Model: { asset: "primitive:plane" },
            Material: { base_color: rgba([0.9, 0.25, 0.2]), metallic: 0, roughness: 0.8 },
            Emissive: { color: rgba([1, 0.3, 0.2]), intensity: 0.6 },
          },
          "gate",
        );
      }
      if (ch === "*") s.packs.push(p);
      if (ch === "P") s.home = p;
    }
  }
  s.nav = engine.find("nav-area")!.id;
}

// What a new game starts with: full health, every health pack, the first wave on its way.
function setup(s: any): void {
  s.result = "playing";
  s.wave = 0;
  s.kills = 0;
  s.enemies = [] as number[];
  s.queue = [] as { tick: number; kind: string; gate: number }[];
  s.pickups = s.packs.map((p: Spot) => ({ x: p.x, z: p.z, id: spawnPickup(p) }));
  s.clearSince = engine.tick;
  banner(CONFIG.title, 2);
}

function spawnPickup(p: Spot): number {
  const l = look("pickup", 0);
  l.Transform.translation = { x: p.x, y: 0.45, z: p.z };
  if (CONFIG.art.pickup.kind !== "model") l.Transform.scale = { x: 0.45, y: 0.45, z: 0.45 };
  l.Emissive = { color: rgba([0.4, 1, 0.5]), intensity: 1.2 };
  return engine.spawn(l, "pickup").id;
}

export function spawnPlayer(self: Entity): void {
  const s = self.state;
  const h = s.home;
  const id = engine.spawn(
    {
      Transform: { translation: { x: h.x, y: BODY_Y + 0.02, z: h.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } },
      CharacterController: { speed: 20, jump_speed: 0, gravity: 20, mass: 70, move_x: "", move_forward: "", jump: "" },
      MoveIntent: { velocity: { x: 0, y: 0, z: 0 }, jump: false },
      Collider: capsule(0.35, 0.45),
      RigidBody: { kind: "Kinematic", gravity_scale: 1, linear_damping: 0, angular_damping: 0, lock_rotations: true },
      Script: { path: "scripts/game.ts" },
      Tags: { tags: ["player"] },
    },
    "player",
    { role: "player", auto: s.auto },
  ).id;
  s.player = id;
  if (CONFIG.art.player.kind === "model") dress(id, "player", BODY_Y);
  else {
    const l = look("player", 0);
    const p = engine.entity(id)!;
    p.set("Model", l.Model);
    p.set("Material", l.Material);
    // A nose shows where it aims.
    engine.spawn(
      {
        ChildOf: { parent: id, translation: { x: 0, y: 0.25, z: 0.42 }, rotation: IDENTITY, scale: { x: 0.18, y: 0.18, z: 0.4 } },
        Model: { asset: "primitive:cube" },
        Material: { base_color: rgba(CONFIG.colors.accent), metallic: 0, roughness: 0.5 },
      },
      "nose",
    );
  }
  hud(s);
}

function spawnEnemy(s: any, kind: string, gate: Spot): void {
  const E = CONFIG.ENEMY;
  const shooter = kind === "shoot";
  const tint: Rgb = shooter ? [1, 0.75, 0.3] : [1, 1, 1];
  const e: any = {
    Transform: { translation: { x: gate.x, y: ENEMY_Y, z: gate.z }, rotation: IDENTITY, scale: { x: 1, y: 1, z: 1 } },
    Collider: capsule(0.35, 0.3),
    RigidBody: { kind: "Kinematic", gravity_scale: 0, linear_damping: 0, angular_damping: 0, lock_rotations: true },
    NavAgent: {
      acceleration: 12, active: true, arrive_distance: 0.3, drive: "Direct", height: ENEMY_Y, radius: 0.4,
      speed: shooter ? E.speed * 0.8 : E.speed, surface: s.nav, goal: { x: gate.x, y: 0, z: gate.z },
    },
    Script: { path: "kits/enemies/enemy_body.ts" },
    Tags: { tags: ["enemy"] },
  };
  if (CONFIG.art.enemy.kind !== "model") {
    const l = look("enemy", 0, tint);
    e.Model = l.Model;
    e.Material = l.Material;
  }
  const enemy = {
    // Eyes at the height the player's shots fly: what an enemy sees can be shot back.
    behaviour: kind, target: "player", sight: 60, fov: 360, eye: BODY_Y - ENEMY_Y, think_every: 4, lose_seconds: 1.5,
    // Out of sight behind cover they head for the middle, where the player is seen again.
    points: [s.home], wait_seconds: 0.5,
    touch: { range: 1.1, damage: 1, every: E.touchEvery },
    keep: { min: 4, max: 7 }, shoot: { range: E.shootRange, damage: 1, every: E.shootEvery },
    hp: shooter ? E.shootHp : E.chaseHp,
  };
  const id = engine.spawn(e, "enemy", { enemy }).id;
  if (CONFIG.art.enemy.kind === "model") dress(id, "enemy", ENEMY_Y, tint);
  s.enemies.push(id);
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
  const h = p ? p.state.health : null;
  const hp = h ? `  HEALTH ${h.hp}/${h.max}` : "";
  const auto = s.auto ? "  AUTOPILOT" : "";
  ui.text = `WAVE ${Math.max(1, s.wave)}/${CONFIG.waves.length}${hp}  KILLS ${s.kills}${auto}`;
  if (ui.text !== text.get("UiText")!.text) text.set("UiText", ui);
}

function restart(s: any): void {
  for (const id of s.enemies) if (engine.entity(id)) engine.destroy(id);
  for (const p of s.pickups) if (engine.entity(p.id)) engine.destroy(p.id);
  engine.cancel();
  setup(s);
  if (s.player) engine.send(s.player, "reset", { x: s.home.x, z: s.home.z });
  else engine.after(0.1, spawnPlayer);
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
  const tick = engine.tick;
  // Dead enemies go; the living stay in the list.
  const alive: number[] = [];
  for (const id of s.enemies) {
    const e = engine.entity(id);
    if (!e) continue;
    if (e.state.enemy && e.state.enemy.state === "dead") {
      s.kills += 1;
      announce("kill", { enemy: id });
      engine.destroy(id);
    } else alive.push(id);
  }
  s.enemies = alive;
  // A clear field starts the clock; after `waveDelay` the next wave leaves the gates, one
  // enemy after another, or the game is won.
  if (s.queue.length === 0 && alive.length === 0) {
    if (s.clearSince < 0) {
      s.clearSince = tick;
      // A cleared wave gives back `waveHeal` points, so long arenas stay fair.
      const p = s.player ? engine.entity(s.player) : null;
      if (p && s.wave > 0 && CONFIG.waveHeal > 0) engine.send(p, "heal", { amount: CONFIG.waveHeal });
    }
    if (tick - s.clearSince >= Math.round(CONFIG.waveDelay / engine.dt)) {
      s.clearSince = -1;
      if (s.wave >= CONFIG.waves.length) {
        s.result = "won";
        s.wonTick = tick;
        announce("won", { kills: s.kills, tick });
        banner(CONFIG.words.win, 0);
        hud(s);
        return;
      }
      const [chase, shoot] = CONFIG.waves[s.wave];
      s.wave += 1;
      const every = Math.max(1, Math.round(CONFIG.spawnEvery / engine.dt));
      for (let i = 0; i < chase + shoot; i++) {
        // Shooters come last in a wave.
        s.queue.push({ tick: tick + i * every, kind: i < chase ? "chase" : "shoot", gate: (s.wave + i) % s.gates.length });
      }
      announce("wave", { wave: s.wave });
      banner(`WAVE ${s.wave}`, 1.5);
    }
  }
  while (s.queue.length > 0 && s.queue[0].tick <= tick) {
    const q = s.queue.shift();
    spawnEnemy(s, q.kind, s.gates[q.gate]);
  }
  const p = s.player ? engine.entity(s.player) : null;
  if (p) {
    const h = p.state.health;
    if (h && h.dead) {
      s.result = "lost";
      announce("lost", { wave: s.wave });
      banner(CONFIG.words.lose, 0);
    }
    // Health packs heal one point when the player needs it and walks over one.
    const at = p.get("Transform")!.translation;
    const keep: any[] = [];
    for (const k of s.pickups) {
      const dx = at.x - k.x;
      const dz = at.z - k.z;
      if (dx * dx + dz * dz < 0.64 && h && h.hp < h.max && !h.dead) {
        engine.send(p, "heal", { amount: 1 });
        engine.destroy(k.id);
        announce("pickup", { left: s.pickups.length - 1 });
      } else keep.push(k);
    }
    s.pickups = keep;
  }
  hud(s);
}

// ---------------------------------------------------------------------------------------
// The player entity

function startPlayer(self: Entity): void {
  const P = CONFIG.PLAYER;
  self.state.topdown = { speed: P.speed, dodge_speed: P.dodge_speed, dodge_seconds: P.dodge_seconds, dodge_cooldown: P.dodge_cooldown };
  topdown.init(self);
  // The gun fires along the body's local +Z, which the topdown kit turns to the aim.
  self.state.weapon = { ...CONFIG.GUN, hurts: "enemy", muzzle: { x: 0, y: 0, z: 0.55 }, look: { size: 0.22, color: { r: 1, g: 0.85, b: 0.3 } } };
  weapon.init(self);
  self.state.health = { max: P.hp, safe_seconds: 0.6 };
  health.init(self);
}

function onPlayerMessage(self: Entity, m: Message): void {
  if (m.kind === "reset") {
    health.revive(self);
    self.patch("Transform", { translation: { x: m.detail.x, y: BODY_Y + 0.02, z: m.detail.z } });
    self.state.move = topdown.fresh();
    self.set("MoveIntent", { velocity: { x: 0, y: 0, z: 0 }, jump: false });
    return;
  }
  // A dodge passes through hits; so does a finished game.
  const game = engine.entity(GAME);
  if (m.kind === "damage" && (topdown.dodging(self) || (game && game.state.result !== "playing"))) return;
  const before = self.state.health.hp;
  health.onMessage(self, m);
  if (self.state.health.hp < before) announce("hurt", { hp: self.state.health.hp });
}

function updatePlayer(self: Entity): void {
  if (engine.justPressed("autoplay")) self.state.auto = !self.state.auto;
  const game = engine.entity(GAME);
  const playing = game !== null && game.state.result === "playing" && !self.state.health.dead;
  let c: topdown.Pad = { mx: 0, my: 0, ax: 0, ay: 0, dodge: false };
  let fire = false;
  if (playing && self.state.auto) {
    const a = autopilot(self);
    c = a.pad;
    fire = a.fire;
  } else if (playing) {
    c = topdown.pad();
    // Twin-stick: pushing the right stick fires as well as aims.
    fire = engine.pressed("fire") || c.ax * c.ax + c.ay * c.ay > 0.5;
  }
  topdown.drive(self, c);
  if (fire) weapon.fire(self);
  weapon.update(self);
}

// Autopilot. Aims at the nearest enemy it can see (else the nearest) and fires when the shot
// is clear. Every 6 ticks it picks a tile within four steps (breadth-first over the map) that
// is far from enemies, close, off the walls and, when no enemy is in sight, nearer the
// nearest one; when hurt, health packs count too. It walks to that tile's next step and
// dodges a chaser that gets too close.
const SHOT_BONUS = 2; // what a clear line of fire is worth to `plan`, in metres of distance

const STEPS: [number, number][] = [
  [1, 0],
  [-1, 0],
  [0, 1],
  [0, -1],
];

const tileOf = (x: number, z: number): [number, number] => [Math.round(x + (W - 1) / 2), Math.round(z + (H - 1) / 2)];

// The test a shot makes: a ball of `radius` swept from the muzzle, so a target whose centre
// ray passes a cover's edge does not count as clear. Firing uses the gun's own radius; picking
// a tile to stand on a wider one, so a line still holds when the player stops a little short.
function clearShot(self: Entity, from: Vec3, e: Entity, to: { x: number; z: number }, radius: number): boolean {
  const dx = to.x - from.x;
  const dz = to.z - from.z;
  const d = Math.sqrt(dx * dx + dz * dz);
  if (d < 0.6) return true;
  const ux = dx / d;
  const uz = dz / d;
  const start = { x: from.x + ux * 0.55, y: from.y, z: from.z + uz * 0.55 };
  const hit = engine.shapeCast({ Ball: { radius } }, start, { x: ux, y: 0, z: uz }, d, { exclude: self, skipSensors: true });
  return hit !== null && hit.entity.id === e.id;
}

function autopilot(self: Entity): { pad: topdown.Pad; fire: boolean } {
  const me = self.get("Transform")!.translation;
  const foes: { x: number; z: number; d: number; chase: boolean; clear: boolean; e: Entity }[] = [];
  let best: any = null;
  for (const e of engine.tagged("enemy")) {
    if (e.state.enemy && e.state.enemy.state === "dead") continue;
    const p = e.get("Transform")!.translation;
    const d = Math.hypot(p.x - me.x, p.z - me.z);
    const clear = clearShot(self, me, e, p, CONFIG.GUN.radius);
    const f = { x: p.x, z: p.z, d, chase: !(e.state.enemy && e.state.enemy.behaviour === "shoot"), clear, e };
    foes.push(f);
    if (!best || (f.clear ? 0 : 100) + f.d < (best.clear ? 0 : 100) + best.d) best = f;
  }
  const ap = self.state.ap ?? (self.state.ap = { tx: 0, tz: 0, has: false, goal: -1 });
  if (engine.tick % 6 === 0) plan(self, me, foes, ap);
  const pad: topdown.Pad = { mx: 0, my: 0, ax: 0, ay: 0, dodge: false };
  if (ap.has) {
    const dx = ap.tx - me.x;
    const dz = ap.tz - me.z;
    const d = Math.hypot(dx, dz);
    if (d > 0.06) {
      const k = Math.min(1, d / 0.6) / d;
      pad.mx = dx * k;
      pad.my = -dz * k;
    }
  }
  let fire = false;
  if (best) {
    pad.ax = (best.x - me.x) / Math.max(best.d, 0.01);
    pad.ay = -(best.z - me.z) / Math.max(best.d, 0.01);
    fire = best.clear;
  }
  const moving = pad.mx * pad.mx + pad.my * pad.my > 0.04;
  pad.dodge = moving && foes.some((f) => f.chase && f.d < 1.3);
  return { pad, fire };
}

// Picks where to go next (see `autopilot`): sets `ap.tx`, `ap.tz` to the centre of the first
// step on the way to the best tile.
function plan(self: Entity, me: Vec3, foes: { x: number; z: number; d: number; chase: boolean; clear: boolean; e: Entity }[], ap: any): void {
  const [c0, r0] = tileOf(me.x, me.z);
  const game = engine.entity(GAME);
  const h = self.state.health;
  const packs: Spot[] = game && h.hp <= h.max - 2 ? game.state.pickups : [];
  const seen = foes.some((f) => f.clear);
  let near: any = null;
  for (const f of foes) if (!near || f.d < near.d) near = f;
  const first = new Map<number, number>();
  const depth = new Map<number, number>();
  const start = r0 * W + c0;
  depth.set(start, 0);
  first.set(start, start);
  const queue = [start];
  const scores: number[] = [];
  let bestKey = start;
  let bestScore = -1e9;
  for (let i = 0; i < queue.length; i++) {
    const k = queue[i];
    const c = k % W;
    const r = Math.floor(k / W);
    const dep = depth.get(k)!;
    const p = world(c, r);
    let score = -0.3 * dep;
    // Away from enemies: chasers count more, and nothing is gained past 6 m.
    for (const f of foes) {
      const d = Math.hypot(f.x - p.x, f.z - p.z);
      score += (f.chase ? 1.0 : 0.5) * Math.min(d, 6) / Math.max(foes.length, 1);
      if (d < 2) score -= f.chase ? 4 : 2;
    }
    // Off the walls: a tile next to one is a trap.
    for (const [dc, dr] of STEPS) if (solid(tileAt(c + dc, r + dr))) score -= 0.6;
    // Nothing in sight: towards the nearest enemy.
    if (!seen && near) score -= 0.8 * Math.hypot(near.x - p.x, near.z - p.z);
    for (const k2 of packs) score -= 1.5 * Math.hypot(k2.x - p.x, k2.z - p.z);
    // Stay with the last pick unless another tile is clearly better (no back and forth).
    if (ap.has && k === ap.goal) score += 0.5;
    scores.push(score);
    if (dep >= 4) continue;
    for (const [dc, dr] of STEPS) {
      const nc = c + dc;
      const nr = r + dr;
      const nk = nr * W + nc;
      if (solid(tileAt(nc, nr)) || depth.has(nk)) continue;
      depth.set(nk, dep + 1);
      first.set(nk, dep === 0 ? nk : first.get(k)!);
      queue.push(nk);
    }
  }
  // A tile with a clear shot at the nearest enemy scores `SHOT_BONUS` more, so cover does not
  // stall the fight. Each test is a shape cast, so tiles are tried best first and only while
  // the bonus could still win: a few casts a plan instead of one per tile.
  const order = queue.map((_, i) => i).sort((a, b) => scores[b] - scores[a] || a - b);
  for (const i of order) {
    if (scores[i] + (near ? SHOT_BONUS : 0) < bestScore) break;
    const k = queue[i];
    const p = world(k % W, Math.floor(k / W));
    let score = scores[i];
    if (near && clearShot(self, { x: p.x, y: me.y, z: p.z }, near.e, near, 0.3)) score += SHOT_BONUS;
    if (score > bestScore) {
      bestScore = score;
      bestKey = k;
    }
  }
  ap.goal = bestKey;
  const step = first.get(bestKey)!;
  // The best tile itself when it is one step away or the player is on it.
  const t = depth.get(bestKey)! <= 1 ? bestKey : step;
  const p = world(t % W, Math.floor(t / W));
  ap.tx = p.x;
  ap.tz = p.z;
  ap.has = true;
}
